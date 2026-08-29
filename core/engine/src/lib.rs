//! stash-engine: the local, synchronous state machine one device runs —
//! its identity, membership view, current epoch key, item log, and HLC clock.
//! Composes `stash-crypto` + `stash-schema` + `stash-crdt` into the actual
//! per-device behavior described in technical.md.
//!
//! Persistence is real and complete for a restarted device: `new_genesis_with_storage`/
//! `new_unpaired_with_storage`/`open` back the item log with
//! `stash-storage::ItemOpStore`, membership with `MembershipOpStore`, the
//! current epoch with `EpochStore` (all SQLite), and attachments with
//! `BlobStore` (disk) — see `add_attachment`/`get_attachment_plaintext` for
//! the last one. The one thing this crate doesn't persist is the device's
//! own private keys (`DeviceIdentity`) — `stash_crypto::DeviceIdentity::
//! to_secret_bytes`/`from_secret_bytes` exist for whoever calls `open` to
//! reload them from wherever *they* keep secrets (a platform keystore,
//! typically); this crate has no opinion on that.
//!
//! `seal_for`/`seal_for_all_members`/`open_from_mailbox` turn that state
//! machine's ops into real, encrypted `WireEnvelope`s and back (see
//! `stash_crdt::envelope`) — the `sync` module drives those against both a
//! real `stash_transport::MailboxClient` (relay) and `DirectConnection`
//! (LAN TCP). mDNS peer discovery has no counterpart here yet; `bridge/`
//! will eventually wrap `sync`'s loop, not `Engine` directly.
//!
//! `pair_request`/`accept_pair_request`/`apply_pair_response` bootstrap a
//! brand-new device into an existing one's group (see `new_unpaired`) —
//! real now, not a test-only shortcut, and (per the above) it survives
//! restart too.

use std::path::Path;

use stash_crdt::{
    accept_pair_request as crdt_accept_pair_request, apply_catchup_response as crdt_apply_catchup_response,
    apply_pair_response as crdt_apply_pair_response, apply_rotation,
    handle_catchup_request as crdt_handle_catchup_request, initiate_rotation, new_item_id,
    open_log_entry, seal_log_entry, self_signed_join, signed_leave, ControlError, EnvelopeError,
    EpochState, HlcClock, ItemLog, MembershipSet, PairingError, RotationError, RotationOutcome,
};
use stash_crypto::{CryptoError, DeviceIdentity};
use stash_schema::{
    AttachmentRef, DeviceId, DevicePublicIdentity, EpochCatchupRequest, EpochCatchupResponse,
    EpochRotate, ItemId, ItemOp, LogEntry, MailboxToken, MembershipOp, PairResponse, StashItem,
    WireEnvelope,
};
use stash_storage::{BlobStore, EpochStore, ItemOpStore, MembershipOpStore};

pub mod background;
pub mod sync;

/// AEAD nonce for attachment blob encryption. Fixed (all-zero) rather than
/// random is safe specifically because `blob_key` is single-use: a fresh
/// random key is generated per attachment and never reused for any other
/// plaintext, so nonce *reuse* — the actual hazard a fixed nonce would
/// otherwise create — never applies here.
const ATTACHMENT_NONCE: [u8; 12] = [0u8; 12];

pub struct Engine {
    identity: DeviceIdentity,
    membership: MembershipSet,
    /// `None` until this device has joined/started a group's current
    /// epoch — bootstrapping the very first epoch is `pair_request`/
    /// `accept_pair_request`/`apply_pair_response`'s job (technical.md
    /// section 7's PAIR_REQUEST/PAIR_RESPONSE), or `new_genesis` if this
    /// device is starting a brand-new group of its own.
    epoch: Option<EpochState>,
    items: ItemLog,
    clock: HlcClock,
    /// `None` for a purely in-memory engine (tests, or a caller that persists
    /// elsewhere). `Some` once opened via `new_genesis_with_storage`/`open`.
    item_store: Option<ItemOpStore>,
    /// Same lifecycle as `item_store` — `None` until opened with storage.
    blob_store: Option<BlobStore>,
    /// Same lifecycle as `item_store`.
    membership_store: Option<MembershipOpStore>,
    /// Same lifecycle as `item_store`.
    epoch_store: Option<EpochStore>,
}

/// Failure opening a persisted `Engine` — wraps both the item-op SQLite store
/// and the blob disk store's error types.
#[derive(Debug)]
pub enum OpenError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
}

impl From<rusqlite::Error> for OpenError {
    fn from(e: rusqlite::Error) -> Self {
        OpenError::Sqlite(e)
    }
}

impl From<std::io::Error> for OpenError {
    fn from(e: std::io::Error) -> Self {
        OpenError::Io(e)
    }
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Sqlite(e) => write!(f, "item log storage error: {e}"),
            OpenError::Io(e) => write!(f, "blob storage error: {e}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// Failure adding or reading back an encrypted attachment.
#[derive(Debug)]
pub enum AttachmentError {
    /// This `Engine` has no local blob store configured — use
    /// `new_genesis_with_storage`/`open` instead of `new_genesis`.
    NoBlobStore,
    Io(std::io::Error),
    /// The item references a `blob_id` this device doesn't have on disk —
    /// e.g. an attachment from a peer whose blob hasn't been fetched onto
    /// this device yet. The item log only ever carries the attachment's
    /// metadata (`AttachmentRef`); the caller fetches and stores the
    /// ciphertext itself separately, then retries — see
    /// `Engine::store_attachment_ciphertext`.
    BlobMissing,
    Crypto(CryptoError),
}

impl From<std::io::Error> for AttachmentError {
    fn from(e: std::io::Error) -> Self {
        AttachmentError::Io(e)
    }
}

impl From<CryptoError> for AttachmentError {
    fn from(e: CryptoError) -> Self {
        AttachmentError::Crypto(e)
    }
}

impl std::fmt::Display for AttachmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AttachmentError::NoBlobStore => write!(f, "this engine has no local blob store configured"),
            AttachmentError::Io(e) => write!(f, "blob I/O error: {e}"),
            AttachmentError::BlobMissing => write!(f, "referenced blob is not present locally"),
            AttachmentError::Crypto(e) => write!(f, "attachment crypto error: {e}"),
        }
    }
}

impl std::error::Error for AttachmentError {}

/// Failure sealing an outgoing envelope or opening/applying an incoming one.
#[derive(Debug)]
pub enum EngineError {
    /// This device has no current epoch — nothing to seal/open under.
    NoEpoch,
    Rotation(RotationError),
    Envelope(EnvelopeError),
    Pairing(PairingError),
    Control(ControlError),
}

impl From<RotationError> for EngineError {
    fn from(e: RotationError) -> Self {
        EngineError::Rotation(e)
    }
}

impl From<EnvelopeError> for EngineError {
    fn from(e: EnvelopeError) -> Self {
        EngineError::Envelope(e)
    }
}

impl From<PairingError> for EngineError {
    fn from(e: PairingError) -> Self {
        EngineError::Pairing(e)
    }
}

impl From<ControlError> for EngineError {
    fn from(e: ControlError) -> Self {
        EngineError::Control(e)
    }
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::NoEpoch => write!(f, "this engine has no current epoch"),
            EngineError::Rotation(e) => write!(f, "{e}"),
            EngineError::Envelope(e) => write!(f, "{e}"),
            EngineError::Pairing(e) => write!(f, "{e}"),
            EngineError::Control(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// What applying an opened `WireEnvelope` actually did.
#[derive(Debug)]
pub enum InboundEvent {
    ItemApplied,
    MembershipApplied,
    EpochRotationApplied(RotationOutcome),
    /// A peer requested the current epoch secret; `response` is ready to
    /// seal and send back — over the *control* channel (`seal_for_control`),
    /// not `seal_for`, since the requester by definition isn't on the
    /// current epoch and can't be reached the regular way.
    CatchupRequestReceived(EpochCatchupResponse),
    CatchupResponseApplied,
}

impl Engine {
    /// Shared setup for both constructors below: this device registered in
    /// its own (so far single-member) membership view, no epoch yet.
    fn new_bare(identity: DeviceIdentity) -> Self {
        let mut membership = MembershipSet::new();
        membership
            .apply(&self_signed_join(&identity))
            .expect("a device's own self-signed join always verifies");
        let clock = HlcClock::new(&identity.device_id());

        Self {
            epoch: None,
            identity,
            membership,
            items: ItemLog::new(),
            clock,
            item_store: None,
            blob_store: None,
            membership_store: None,
            epoch_store: None,
        }
    }

    /// Starts a brand-new, single-device stash: this device is the sole
    /// member, at epoch 1, with a freshly generated secret. Purely
    /// in-memory — see `new_genesis_with_storage` for a persisted variant.
    ///
    /// A second device instead joins an *existing* stash via pairing — see
    /// `new_unpaired`/`pair_request`/`accept_pair_request`/`apply_pair_response`.
    pub fn new_genesis(identity: DeviceIdentity) -> Self {
        let mut engine = Self::new_bare(identity);
        engine.epoch = Some(EpochState {
            epoch: 1,
            secret: stash_crypto::random_secret(),
        });
        engine
    }

    /// Starts a fresh device that hasn't joined any group yet — no epoch,
    /// just itself in its own membership view. Use `pair_request` to build
    /// what to show/send an existing device (a QR code, typically), and
    /// `apply_pair_response` on what comes back to actually join.
    pub fn new_unpaired(identity: DeviceIdentity) -> Self {
        Self::new_bare(identity)
    }

    /// Opens item/membership/blob/epoch stores under `data_dir` and, since
    /// they start out empty for a brand-new `data_dir`, persists whatever
    /// this engine already has in memory (the self-join every constructor
    /// produces, and `new_genesis`'s freshly-generated epoch, if any) so
    /// nothing from before storage was attached is silently lost.
    fn attach_storage(&mut self, data_dir: &Path) -> Result<(), OpenError> {
        let item_store = ItemOpStore::open(data_dir.join("items.sqlite3"))?;
        let membership_store = MembershipOpStore::open(data_dir.join("membership.sqlite3"))?;
        let epoch_store = EpochStore::open(data_dir.join("epoch.sqlite3"))?;
        let blob_store = BlobStore::open(data_dir.join("blobs"))?;

        membership_store.append(&self_signed_join(&self.identity))?;
        if let Some(epoch) = &self.epoch {
            epoch_store.save(epoch.epoch, &epoch.secret)?;
        }

        self.item_store = Some(item_store);
        self.membership_store = Some(membership_store);
        self.epoch_store = Some(epoch_store);
        self.blob_store = Some(blob_store);
        Ok(())
    }

    /// Like `new_genesis`, but membership, epoch, and every item mutation
    /// are durably persisted under `data_dir` (SQLite for the first two —
    /// see `stash_storage::{MembershipOpStore, EpochStore, ItemOpStore}` —
    /// plus a disk-backed blob store for attachments).
    pub fn new_genesis_with_storage(identity: DeviceIdentity, data_dir: impl AsRef<Path>) -> Result<Self, OpenError> {
        let mut engine = Self::new_genesis(identity);
        engine.attach_storage(data_dir.as_ref())?;
        Ok(engine)
    }

    /// Like `new_unpaired`, but persisted the same way as
    /// `new_genesis_with_storage` — pairing afterward (`apply_pair_response`)
    /// persists the resulting membership + epoch the same as any other
    /// mutation would.
    pub fn new_unpaired_with_storage(identity: DeviceIdentity, data_dir: impl AsRef<Path>) -> Result<Self, OpenError> {
        let mut engine = Self::new_unpaired(identity);
        engine.attach_storage(data_dir.as_ref())?;
        Ok(engine)
    }

    /// Resumes a device from a previously-persisted item log, membership
    /// log, epoch, and blob store at `data_dir`. If no epoch was ever
    /// saved (the device was persisted before finishing pairing),
    /// `current_epoch()` comes back `None`, same as a fresh `new_unpaired`.
    pub fn open(identity: DeviceIdentity, data_dir: impl AsRef<Path>) -> Result<Self, OpenError> {
        let data_dir = data_dir.as_ref();

        let item_store = ItemOpStore::open(data_dir.join("items.sqlite3"))?;
        let mut items = ItemLog::new();
        for op in item_store.all_ops()? {
            items.apply(op);
        }

        let membership_store = MembershipOpStore::open(data_dir.join("membership.sqlite3"))?;
        let mut membership = MembershipSet::new();
        for op in membership_store.all_ops()? {
            if let Err(e) = membership.apply(&op) {
                eprintln!("stash-engine: failed to replay membership op: {e}");
            }
        }
        // Guarantee self-knowledge even if the store predates this device
        // ever persisting its own join (or predates this feature entirely).
        let _ = membership.apply(&self_signed_join(&identity));

        let epoch_store = EpochStore::open(data_dir.join("epoch.sqlite3"))?;
        let epoch = epoch_store.load()?.map(|(epoch, secret)| EpochState { epoch, secret });

        let blob_store = BlobStore::open(data_dir.join("blobs"))?;
        let clock = HlcClock::new(&identity.device_id());

        Ok(Self {
            identity,
            membership,
            epoch,
            items,
            clock,
            item_store: Some(item_store),
            blob_store: Some(blob_store),
            membership_store: Some(membership_store),
            epoch_store: Some(epoch_store),
        })
    }

    fn persist(&self, op: &ItemOp) {
        let Some(store) = &self.item_store else {
            return;
        };
        // Best-effort for MVP: a failed disk write here means this device's
        // local durability guarantee is broken for this one op, but the
        // in-memory state (and thus what gets broadcast to peers) is already
        // correct regardless — see stash-storage's own tests for the disk path.
        if let Err(e) = store.append(op) {
            eprintln!("stash-engine: failed to persist item op: {e}");
        }
    }

    /// Same best-effort persistence as `persist`, for membership ops. Every
    /// place that mutates `self.membership` goes through this (or through a
    /// method that itself does), so no mutation path can forget to persist.
    fn persist_membership_op(&self, op: &MembershipOp) {
        let Some(store) = &self.membership_store else {
            return;
        };
        if let Err(e) = store.append(op) {
            eprintln!("stash-engine: failed to persist membership op: {e}");
        }
    }

    /// Same best-effort persistence as `persist`, for the current epoch.
    /// Call after every `self.epoch = Some(...)` assignment.
    fn persist_epoch(&self) {
        let (Some(store), Some(epoch)) = (&self.epoch_store, &self.epoch) else {
            return;
        };
        if let Err(e) = store.save(epoch.epoch, &epoch.secret) {
            eprintln!("stash-engine: failed to persist epoch state: {e}");
        }
    }

    pub fn device_id(&self) -> DeviceId {
        self.identity.device_id()
    }

    pub fn public_identity(&self) -> DevicePublicIdentity {
        DevicePublicIdentity {
            device_id: self.identity.device_id(),
            ed25519_public: self.identity.ed25519_public_bytes(),
            x25519_public: self.identity.x25519_public_bytes(),
        }
    }

    /// This device's own `Join`, for broadcasting to a peer during pairing.
    pub fn own_join_op(&self) -> MembershipOp {
        self_signed_join(&self.identity)
    }

    pub fn current_epoch(&self) -> Option<&EpochState> {
        self.epoch.as_ref()
    }

    // --- Pairing ------------------------------------------------------------

    /// This device's pairing request: just its own `Join`, meant to be
    /// shown/sent (a QR code, typically) to an already-in-the-group device.
    /// Identical to `own_join_op` — kept as its own method so call sites read
    /// as what they're doing (pairing) rather than an implementation detail
    /// (it happens to reuse `Join`).
    pub fn pair_request(&self) -> MembershipOp {
        self.own_join_op()
    }

    /// The existing device's half: verifies `request`, applies it to this
    /// device's own membership, and returns the `PairResponse` to send back
    /// over the same out-of-band channel `request` arrived on.
    ///
    /// Applying `request` here only updates *this* device's view — like any
    /// other `MembershipOp`, it still needs broadcasting to the rest of the
    /// group via the normal sync path (`sync::broadcast`/`send_over_direct`)
    /// for everyone else to learn about the new device.
    pub fn accept_pair_request(&mut self, request: &MembershipOp) -> Result<PairResponse, EngineError> {
        self.apply_membership_op(request)?;
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        Ok(crdt_accept_pair_request(&self.identity, epoch, request)?)
    }

    /// The new device's half: verifies `response`, adopts the responder as
    /// a member alongside itself, and adopts the current epoch.
    pub fn apply_pair_response(&mut self, response: &PairResponse) -> Result<(), EngineError> {
        let (sender_join, epoch_state) = crdt_apply_pair_response(&self.identity, response)?;
        self.membership.apply(&sender_join)?;
        self.persist_membership_op(&sender_join);
        self.epoch = Some(epoch_state);
        self.persist_epoch();
        Ok(())
    }

    // --- Membership -----------------------------------------------------

    pub fn apply_membership_op(&mut self, op: &MembershipOp) -> Result<(), RotationError> {
        self.membership.apply(op)?;
        self.persist_membership_op(op);
        Ok(())
    }

    pub fn is_active_member(&self, device_id: &DeviceId) -> bool {
        self.membership.is_active(device_id)
    }

    pub fn active_members(&self) -> impl Iterator<Item = &DevicePublicIdentity> {
        self.membership.active_members()
    }

    /// Removes `target` and rotates to `next_epoch`, updating this device's
    /// own epoch state. Returns the `Leave` + `EpochRotate` to broadcast to
    /// the rest of the group (technical.md section 9.2).
    pub fn remove_device(
        &mut self,
        target: DeviceId,
        next_epoch: u64,
    ) -> Result<(MembershipOp, EpochRotate), RotationError> {
        let leave = signed_leave(&self.identity, target);
        self.membership.apply(&leave)?;
        self.persist_membership_op(&leave);
        let (rotate, new_epoch) = initiate_rotation(&self.identity, &self.membership, target, next_epoch)?;
        self.epoch = Some(new_epoch);
        self.persist_epoch();
        Ok((leave, rotate))
    }

    /// Applies an `EpochRotate` observed from a peer (LAN or mailbox — the
    /// transport doesn't matter here). Updates this device's own epoch state
    /// if it was a wrap recipient.
    pub fn apply_epoch_rotation(&mut self, rotate: &EpochRotate) -> Result<RotationOutcome, RotationError> {
        let outcome = apply_rotation(&self.identity, &self.membership, rotate)?;
        if let RotationOutcome::Included(state) = &outcome {
            self.epoch = Some(state.clone());
            self.persist_epoch();
        }
        Ok(outcome)
    }

    /// Builds a catch-up request for this device's currently-known epoch
    /// (technical.md section 9.4) — send to any reachable active peer.
    pub fn request_catchup(&self) -> EpochCatchupRequest {
        EpochCatchupRequest {
            requester: self.identity.device_id(),
            known_epoch: self.epoch.as_ref().map(|e| e.epoch).unwrap_or(0),
        }
    }

    /// Answers a peer's catch-up request with a fresh wrap of *this* device's
    /// current epoch secret. Fails if this device has no epoch yet, or if the
    /// requester isn't an active member.
    pub fn handle_catchup_request(
        &self,
        request: &EpochCatchupRequest,
    ) -> Result<EpochCatchupResponse, RotationError> {
        let current = self.epoch.as_ref().ok_or(RotationError::NotActiveMember)?;
        crdt_handle_catchup_request(&self.identity, &self.membership, current, request)
    }

    /// Applies a catch-up response from `responder`, adopting its epoch.
    pub fn apply_catchup_response(
        &mut self,
        responder_x25519_public: &[u8; 32],
        response: &EpochCatchupResponse,
    ) -> Result<(), RotationError> {
        let state = crdt_apply_catchup_response(&self.identity, responder_x25519_public, response)?;
        self.epoch = Some(state);
        self.persist_epoch();
        Ok(())
    }

    // --- Item log ---------------------------------------------------------

    /// Adds a new item, minting a fresh id and an HLC timestamp from
    /// `now_ms`. Returns the `ItemOp` to persist locally (already applied)
    /// and broadcast via `LOG_PUSH`.
    pub fn add_item(&mut self, now_ms: u64, content_type: impl Into<String>, inline_payload: Vec<u8>) -> ItemOp {
        let ts = self.clock.next(now_ms);
        let item = StashItem {
            item_id: new_item_id(),
            created_at: ts,
            modified_at: ts,
            content_type: content_type.into(),
            inline_payload,
            attachment: None,
        };
        let op = ItemOp::Add(item);
        self.items.apply(op.clone());
        self.persist(&op);
        op
    }

    /// Re-emits `item_id` with new content and a fresher HLC timestamp — an
    /// "edit" (technical.md section 5: `Add` doubles as edit). No-op if
    /// `item_id` isn't currently active (e.g. it was already removed, or this
    /// device doesn't have it yet).
    pub fn edit_item(&mut self, now_ms: u64, item_id: ItemId, inline_payload: Vec<u8>) -> Option<ItemOp> {
        let current = self.items.get(&item_id)?.clone();
        let ts = self.clock.next(now_ms);
        let item = StashItem {
            modified_at: ts,
            inline_payload,
            ..current
        };
        let op = ItemOp::Add(item);
        self.items.apply(op.clone());
        self.persist(&op);
        Some(op)
    }

    /// Emits a durable tombstone for `item_id` (shared removal — readme.md).
    pub fn remove_item(&mut self, now_ms: u64, item_id: ItemId) -> ItemOp {
        let tombstone_at = self.clock.next(now_ms);
        let op = ItemOp::Remove {
            item_id,
            tombstone_at,
        };
        self.items.apply(op.clone());
        self.persist(&op);
        op
    }

    /// Encrypts `plaintext` under a fresh single-use key, stores the
    /// ciphertext in the local blob store, and adds an item referencing it
    /// (technical.md sections 3-4's attachment split-payload flow). Requires
    /// a blob store — see `new_genesis_with_storage`/`open`.
    pub fn add_attachment(
        &mut self,
        now_ms: u64,
        content_type: impl Into<String>,
        mime_type: impl Into<String>,
        plaintext: &[u8],
    ) -> Result<ItemOp, AttachmentError> {
        let blob_store = self.blob_store.as_ref().ok_or(AttachmentError::NoBlobStore)?;

        let blob_key = stash_crypto::random_secret();
        let ciphertext = stash_crypto::aead_seal(&blob_key, &ATTACHMENT_NONCE, plaintext)?;
        let size_bytes = ciphertext.len() as u64;
        let blob_id = blob_store.put(&ciphertext)?;

        let ts = self.clock.next(now_ms);
        let item = StashItem {
            item_id: new_item_id(),
            created_at: ts,
            modified_at: ts,
            content_type: content_type.into(),
            inline_payload: Vec::new(),
            attachment: Some(AttachmentRef {
                blob_id,
                size_bytes,
                blob_key,
                mime_type: mime_type.into(),
            }),
        };
        let op = ItemOp::Add(item);
        self.items.apply(op.clone());
        self.persist(&op);
        Ok(op)
    }

    /// Fetches and decrypts the plaintext for `item_id`'s attachment, if it
    /// has one. `Ok(None)` means the item doesn't exist or has no attachment
    /// (not an error, just nothing to fetch) — `Err(BlobMissing)` means it
    /// has one but the ciphertext isn't in this device's local blob store yet.
    pub fn get_attachment_plaintext(&self, item_id: &ItemId) -> Result<Option<Vec<u8>>, AttachmentError> {
        let Some(item) = self.items.get(item_id) else {
            return Ok(None);
        };
        let Some(attachment) = &item.attachment else {
            return Ok(None);
        };
        let blob_store = self.blob_store.as_ref().ok_or(AttachmentError::NoBlobStore)?;
        let ciphertext = blob_store
            .get(&attachment.blob_id)?
            .ok_or(AttachmentError::BlobMissing)?;
        let plaintext = stash_crypto::aead_open(&attachment.blob_key, &ATTACHMENT_NONCE, &ciphertext)?;
        Ok(Some(plaintext))
    }

    /// `item_id`'s `StashItem`, if it's currently active — the general
    /// lookup `active_items()` (an iterator over *all* of them) doesn't
    /// cover; used by a caller that needs one specific item's
    /// `AttachmentRef` (its `blob_id`) without walking the whole list.
    pub fn item(&self, item_id: &ItemId) -> Option<&StashItem> {
        self.items.get(item_id)
    }

    /// Reads an attachment's ciphertext straight from the local blob store,
    /// with no decryption — the sender's upload path needs exactly this to
    /// push the same bytes it just stored locally out to the relay
    /// (`bridge::item_add_attachment`); nothing else should need raw
    /// ciphertext.
    pub fn attachment_ciphertext(&self, blob_id: &[u8; 32]) -> Result<Option<Vec<u8>>, AttachmentError> {
        let blob_store = self.blob_store.as_ref().ok_or(AttachmentError::NoBlobStore)?;
        Ok(blob_store.get(blob_id)?)
    }

    /// Stores an attachment ciphertext fetched from elsewhere (the relay,
    /// typically) into the local blob store — the receiver's counterpart to
    /// `attachment_ciphertext`, for a caller that hit `BlobMissing` and went
    /// and fetched the blob itself (`bridge::item_get_attachment`).
    /// Content-addressed, so this lands at whatever `blob_id` the actual
    /// bytes hash to — which will only match the `blob_id` an `ItemOp`
    /// expects if the fetched bytes are genuinely the right ones; storing
    /// the wrong bytes here can't make `get_attachment_plaintext` return
    /// them under someone else's `blob_id`, it just leaves them as an
    /// orphaned, unreferenced blob.
    pub fn store_attachment_ciphertext(&self, ciphertext: &[u8]) -> Result<[u8; 32], AttachmentError> {
        let blob_store = self.blob_store.as_ref().ok_or(AttachmentError::NoBlobStore)?;
        Ok(blob_store.put(ciphertext)?)
    }

    /// Applies an `ItemOp` observed from a peer, folding its HLC into this
    /// device's clock first (`HlcClock::observe`) so subsequent local events
    /// stay causally after anything this device has seen.
    pub fn apply_remote_item_op(&mut self, now_ms: u64, op: ItemOp) {
        let remote_ts = match &op {
            ItemOp::Add(item) => item.modified_at,
            ItemOp::Remove { tombstone_at, .. } => *tombstone_at,
        };
        self.clock.observe(now_ms, remote_ts);
        self.items.apply(op.clone());
        self.persist(&op);
    }

    pub fn active_items(&self) -> impl Iterator<Item = &StashItem> {
        self.items.active_items()
    }

    pub fn get_item(&self, item_id: &ItemId) -> Option<&StashItem> {
        self.items.get(item_id)
    }

    pub fn compact_tombstones(&mut self, now_ms: u64, window_ms: u64) {
        self.items.compact_tombstones(now_ms, window_ms);
    }

    // --- Wire (seal/open) --------------------------------------------------

    /// This device's own mailbox address for the current epoch — where
    /// peers should push things addressed to it (technical.md section 9.2).
    pub fn own_mailbox_token(&self) -> Result<MailboxToken, EngineError> {
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        Ok(epoch.mailbox_token(&self.identity.device_id()))
    }

    /// Seals `entry` for one specific recipient, returning both the
    /// envelope and the mailbox token it should be pushed to.
    pub fn seal_for(&self, recipient: DeviceId, entry: &LogEntry) -> Result<(MailboxToken, WireEnvelope), EngineError> {
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        let token = epoch.mailbox_token(&recipient);
        let envelope = seal_log_entry(&self.identity, epoch, token, entry)?;
        Ok((token, envelope))
    }

    /// Seals `entry` once per other active member (mailboxes are personal —
    /// there's no shared group inbox, so a broadcast is really N unicasts).
    pub fn seal_for_all_members(&self, entry: &LogEntry) -> Result<Vec<(MailboxToken, WireEnvelope)>, EngineError> {
        let me = self.identity.device_id();
        self.membership
            .active_members()
            .filter(|member| member.device_id != me)
            .map(|member| self.seal_for(member.device_id, entry))
            .collect()
    }

    /// Verifies and decrypts `envelope` (against this device's current epoch
    /// and membership view) and applies whatever it contains. Requires a
    /// current epoch — a device with none (or a stale one) should look to
    /// `open_from_control` instead, which is exactly what that's for.
    pub fn open_from_mailbox(&mut self, now_ms: u64, envelope: &WireEnvelope) -> Result<InboundEvent, EngineError> {
        let epoch = self.epoch.clone().ok_or(EngineError::NoEpoch)?;
        let sender_id = envelope.sender_id;
        let entry = open_log_entry(&epoch, &self.membership, envelope)?;
        self.dispatch_log_entry(now_ms, sender_id, entry)
    }

    /// This device's stable control-channel address — see
    /// `stash_crdt::control`. Unlike `own_mailbox_token`, this never
    /// changes and never requires a current epoch.
    pub fn own_control_token(&self) -> stash_schema::ControlToken {
        stash_crdt::control_token(&self.identity.device_id())
    }

    /// Seals `entry` for `recipient` over the stable control channel —
    /// usable even when this device's own epoch is `None`/stale, since
    /// nothing here depends on any epoch secret. See `stash_crdt::control`.
    pub fn seal_for_control(
        &self,
        recipient: DeviceId,
        entry: &LogEntry,
    ) -> Result<stash_schema::ControlEnvelope, EngineError> {
        Ok(stash_crdt::seal_control_entry(&self.identity, &self.membership, recipient, entry)?)
    }

    /// `seal_for_control` for every other active member — the control-channel
    /// sibling of `seal_for_all_members`, used to double-deliver
    /// `EpochRotate` as a durable breadcrumb (see `stash_crdt::control`).
    pub fn seal_for_control_all_members(&self, entry: &LogEntry) -> Result<Vec<stash_schema::ControlEnvelope>, EngineError> {
        let me = self.identity.device_id();
        self.membership
            .active_members()
            .filter(|member| member.device_id != me)
            .map(|member| self.seal_for_control(member.device_id, entry))
            .collect()
    }

    /// Verifies and decrypts a `ControlEnvelope` and applies whatever it
    /// contains. Works with no current epoch at all — this is precisely
    /// the path a stale/catching-up device uses to recover one (via an
    /// `EpochRotate` breadcrumb or an `EpochCatchupResponse`).
    pub fn open_from_control(
        &mut self,
        now_ms: u64,
        envelope: &stash_schema::ControlEnvelope,
    ) -> Result<InboundEvent, EngineError> {
        let sender_id = envelope.sender_id;
        let entry = stash_crdt::open_control_entry(&self.identity, &self.membership, envelope)?;
        self.dispatch_log_entry(now_ms, sender_id, entry)
    }

    /// Shared apply logic for a decoded `LogEntry`, regardless of which
    /// envelope scheme (mailbox/direct vs. control channel) delivered it.
    fn dispatch_log_entry(&mut self, now_ms: u64, sender_id: DeviceId, entry: LogEntry) -> Result<InboundEvent, EngineError> {
        match entry {
            LogEntry::Item(op) => {
                self.apply_remote_item_op(now_ms, op);
                Ok(InboundEvent::ItemApplied)
            }
            LogEntry::Membership(op) => {
                self.apply_membership_op(&op)?;
                Ok(InboundEvent::MembershipApplied)
            }
            LogEntry::EpochRotate(rotate) => {
                let outcome = self.apply_epoch_rotation(&rotate)?;
                Ok(InboundEvent::EpochRotationApplied(outcome))
            }
            LogEntry::EpochCatchupRequest(request) => {
                let response = self.handle_catchup_request(&request)?;
                Ok(InboundEvent::CatchupRequestReceived(response))
            }
            LogEntry::EpochCatchupResponse(response) => {
                let sender_x25519 = self
                    .membership
                    .get(&sender_id)
                    .map(|d| d.x25519_public)
                    .ok_or(RotationError::NotActiveMember)?;
                self.apply_catchup_response(&sender_x25519, &response)?;
                Ok(InboundEvent::CatchupResponseApplied)
            }
        }
    }
}

// TODO: async actor event loop (tokio::sync::mpsc command channel, spawn,
// event stream out) driving this struct from stash-transport once it has
// real I/O — see bridge/src/api.rs's TODOs, which will sit on top of that
// loop rather than this struct directly.

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> u64 {
        1_700_000_000_000
    }

    #[test]
    fn two_devices_converge_on_concurrently_added_items() {
        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let mut b = Engine::new_genesis(DeviceIdentity::generate());
        // Model them as one shared group: B adopts A's membership+epoch view
        // (in reality this happens via PAIR_REQUEST/RESPONSE).
        b.apply_membership_op(&a.own_join_op()).unwrap();
        a.apply_membership_op(&b.own_join_op()).unwrap();

        let op_from_a = a.add_item(now(), "text/plain", b"from A".to_vec());
        let op_from_b = b.add_item(now(), "text/plain", b"from B".to_vec());

        // Exchange ops (LAN or mailbox — doesn't matter here).
        b.apply_remote_item_op(now(), op_from_a);
        a.apply_remote_item_op(now(), op_from_b);

        assert_eq!(a.active_items().count(), 2);
        assert_eq!(b.active_items().count(), 2);
    }

    #[test]
    fn removed_device_is_excluded_from_the_next_epoch() {
        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let mut c = Engine::new_genesis(DeviceIdentity::generate());
        a.apply_membership_op(&c.own_join_op()).unwrap();
        c.apply_membership_op(&a.own_join_op()).unwrap();
        // Give C A's epoch directly (again, pairing normally does this).
        c.epoch = a.current_epoch().cloned();

        let (leave, rotate) = a.remove_device(c.device_id(), 2).unwrap();
        c.apply_membership_op(&leave).unwrap();

        let outcome = c.apply_epoch_rotation(&rotate).unwrap();
        assert!(matches!(outcome, RotationOutcome::Excluded));
    }

    /// The scenario the control channel exists for: D is offline the moment
    /// A removes C and rotates. D never sees the regular (epoch-N+1-sealed,
    /// epoch-N+1-addressed) broadcast — it's neither reachable nor
    /// decryptable to a device still on epoch N. But A *also* sends the
    /// same `EpochRotate` to D's stable control token, and D — polling that
    /// address whenever it eventually comes back, regardless of how stale
    /// it was — recovers the new epoch from it, no re-pairing needed.
    #[test]
    fn a_device_offline_during_rotation_recovers_via_the_control_channel() {
        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let c = Engine::new_genesis(DeviceIdentity::generate());
        let mut d = Engine::new_genesis(DeviceIdentity::generate());
        a.apply_membership_op(&c.own_join_op()).unwrap();
        a.apply_membership_op(&d.own_join_op()).unwrap();
        d.apply_membership_op(&a.own_join_op()).unwrap();
        d.apply_membership_op(&c.own_join_op()).unwrap();
        d.epoch = a.current_epoch().cloned();

        // D goes offline right here — everything below happens without it.
        let (leave, rotate) = a.remove_device(c.device_id(), 2).unwrap();
        let _ = leave;

        // The regular delivery: sealed under epoch 2, addressed to D's
        // epoch-2 mailbox token — D (still on epoch 1) could neither find
        // nor decrypt this even if it were online to try.
        let (_regular_token, regular_envelope) = a.seal_for(d.device_id(), &LogEntry::EpochRotate(rotate.clone())).unwrap();
        assert!(
            d.open_from_mailbox(now(), &regular_envelope).is_err(),
            "a stale device cannot open a mailbox envelope sealed under an epoch it doesn't have"
        );

        // The control-channel breadcrumb: addressed to D's *stable* token,
        // sealed pairwise — reachable and decryptable regardless of epoch.
        let control_envelope = a.seal_for_control(d.device_id(), &LogEntry::EpochRotate(rotate)).unwrap();
        assert_eq!(control_envelope.control_token, d.own_control_token());

        // D "comes back online" and polls its own (always-computable)
        // control token, finding the breadcrumb waiting.
        let event = d.open_from_control(now(), &control_envelope).unwrap();
        assert!(matches!(event, InboundEvent::EpochRotationApplied(RotationOutcome::Included(_))));
        assert_eq!(d.current_epoch(), a.current_epoch());
    }

    /// The real pairing flow end to end — no `.epoch = ...` shortcut. A new,
    /// unpaired device joins an existing single-device stash, and the two
    /// then converge on an item exactly as if they'd been paired for ages
    /// (proving pairing doesn't just produce matching keys in isolation —
    /// what it produces actually plugs into the rest of `Engine`).
    #[test]
    fn pairing_then_item_sync_converges_two_engines() {
        let mut existing = Engine::new_genesis(DeviceIdentity::generate());
        let mut new_device = Engine::new_unpaired(DeviceIdentity::generate());
        assert!(new_device.current_epoch().is_none());

        let request = new_device.pair_request();
        let response = existing.accept_pair_request(&request).unwrap();
        new_device.apply_pair_response(&response).unwrap();

        assert_eq!(new_device.current_epoch(), existing.current_epoch());
        assert!(existing.is_active_member(&new_device.device_id()));
        assert!(new_device.is_active_member(&existing.device_id()));

        // Prove it's not just matching keys: a real sealed item roundtrips.
        let op = existing.add_item(now(), "text/plain", b"paired for real".to_vec());
        let item_id = item_id_of(&op);
        let (_token, envelope) = existing.seal_for(new_device.device_id(), &LogEntry::Item(op)).unwrap();
        new_device.open_from_mailbox(now(), &envelope).unwrap();

        assert_eq!(new_device.get_item(&item_id).unwrap().inline_payload, b"paired for real");
    }

    #[test]
    fn accepting_a_pair_request_broadcasts_the_new_member_like_any_join() {
        // `accept_pair_request` only updates the accepting device's own
        // membership; propagating to a third device happens through the
        // normal sync path (broadcast/seal_for_all_members), same as any
        // other MembershipOp — this just confirms that plumbing sees it.
        let mut existing = Engine::new_genesis(DeviceIdentity::generate());
        let mut third = Engine::new_genesis(DeviceIdentity::generate());
        existing.apply_membership_op(&third.own_join_op()).unwrap();
        third.apply_membership_op(&existing.own_join_op()).unwrap();
        third.epoch = existing.current_epoch().cloned();

        let new_device = Engine::new_unpaired(DeviceIdentity::generate());
        let request = new_device.pair_request();
        existing.accept_pair_request(&request).unwrap();

        // `existing`'s membership now has three devices (itself, third, and
        // the newly-paired one), so seal_for_all_members targets both peers
        // — self-exclusion, not "just the one this test cares about".
        let sealed = existing.seal_for_all_members(&LogEntry::Membership(request)).unwrap();
        assert_eq!(sealed.len(), 2, "every other member gets notified, including the new device itself");
        let third_token = existing.current_epoch().unwrap().mailbox_token(&third.device_id());
        let (_token, envelope) = sealed
            .iter()
            .find(|(token, _)| *token == third_token)
            .expect("third's mailbox token must be among the recipients");
        third.open_from_mailbox(now(), envelope).unwrap();

        assert!(third.is_active_member(&new_device.device_id()));
    }

    #[test]
    fn edit_then_remove_then_late_edit_stays_removed() {
        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let op = a.add_item(now(), "text/plain", b"v1".to_vec());
        let id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };

        a.edit_item(now() + 1, id, b"v2".to_vec()).unwrap();
        assert_eq!(a.get_item(&id).unwrap().inline_payload, b"v2");

        let remove_op = a.remove_item(now() + 2, id);
        assert!(a.get_item(&id).is_none());

        // A stray late-arriving edit for the same id must not resurrect it.
        a.apply_remote_item_op(
            now() + 3,
            ItemOp::Add(StashItem {
                item_id: id,
                created_at: op_created_at(&op),
                modified_at: 0, // even an "earliest possible" timestamp
                content_type: "text/plain".to_string(),
                inline_payload: b"resurrected?".to_vec(),
                attachment: None,
            }),
        );
        assert!(a.get_item(&id).is_none());
        let _ = remove_op;
    }

    fn op_created_at(op: &ItemOp) -> stash_schema::HlcTimestamp {
        match op {
            ItemOp::Add(item) => item.created_at,
            ItemOp::Remove { tombstone_at, .. } => *tombstone_at,
        }
    }

    #[test]
    fn item_log_survives_a_real_restart() {
        let dir = tempfile::tempdir().unwrap();
        let identity = DeviceIdentity::generate();
        let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();

        let id = {
            let mut engine = Engine::new_genesis_with_storage(identity, dir.path()).unwrap();
            let op = engine.add_item(now(), "text/plain", b"survives restart".to_vec());
            engine.edit_item(now() + 1, item_id_of(&op), b"edited before restart".to_vec());
            item_id_of(&op)
            // `engine` (and its open SQLite connections) drops here.
        };

        // Reconstructing the *same* identity (as a real app would, loading
        // its private keys back from wherever it keeps them) rather than a
        // fresh one — this is now the realistic restart scenario, not a
        // workaround for a persistence gap.
        let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
        let reopened = Engine::open(same_identity, dir.path()).unwrap();
        assert_eq!(
            reopened.get_item(&id).unwrap().inline_payload,
            b"edited before restart"
        );
    }

    /// Membership and epoch now survive restart too, not just the item log —
    /// a device paired into a group, rebooted, and still finds itself a
    /// genuine member with the right epoch, no re-pairing needed.
    #[test]
    fn membership_and_epoch_survive_a_real_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut existing = Engine::new_genesis(DeviceIdentity::generate());

        let new_identity = DeviceIdentity::generate();
        let (ed25519_seed, x25519_secret) = new_identity.to_secret_bytes();
        let new_device_id = new_identity.device_id();

        {
            let mut new_device = Engine::new_unpaired_with_storage(new_identity, dir.path()).unwrap();
            let request = new_device.pair_request();
            let response = existing.accept_pair_request(&request).unwrap();
            new_device.apply_pair_response(&response).unwrap();
            assert_eq!(new_device.current_epoch(), existing.current_epoch());
            // `new_device` (and its open SQLite connections) drops here.
        }

        let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
        let mut reopened = Engine::open(same_identity, dir.path()).unwrap();

        assert_eq!(reopened.device_id(), new_device_id);
        assert_eq!(reopened.current_epoch(), existing.current_epoch());
        assert!(reopened.is_active_member(&existing.device_id()));

        // Not just matching state — prove the reopened engine can still
        // actually participate: a real sealed item from `existing` opens.
        let op = existing.add_item(now(), "text/plain", b"after your reboot".to_vec());
        let item_id = item_id_of(&op);
        let (_token, envelope) = existing.seal_for(reopened.device_id(), &LogEntry::Item(op)).unwrap();
        reopened.open_from_mailbox(now(), &envelope).unwrap();
        assert_eq!(reopened.get_item(&item_id).unwrap().inline_payload, b"after your reboot");
    }

    fn item_id_of(op: &ItemOp) -> ItemId {
        match op {
            ItemOp::Add(item) => item.item_id,
            ItemOp::Remove { item_id, .. } => *item_id,
        }
    }

    #[test]
    fn seal_for_all_members_excludes_self_and_targets_every_peer() {
        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let b = Engine::new_genesis(DeviceIdentity::generate());
        let c = Engine::new_genesis(DeviceIdentity::generate());
        a.apply_membership_op(&b.own_join_op()).unwrap();
        a.apply_membership_op(&c.own_join_op()).unwrap();

        let op = a.add_item(now(), "text/plain", b"broadcast me".to_vec());
        let sealed = a.seal_for_all_members(&LogEntry::Item(op)).unwrap();

        assert_eq!(sealed.len(), 2, "one envelope per other member, none for self");
        let recipients: Vec<MailboxToken> = sealed.iter().map(|(token, _)| *token).collect();
        assert!(recipients.contains(&a.current_epoch().unwrap().mailbox_token(&b.device_id())));
        assert!(recipients.contains(&a.current_epoch().unwrap().mailbox_token(&c.device_id())));
    }

    #[test]
    fn open_from_mailbox_roundtrips_a_membership_op() {
        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let mut b = Engine::new_genesis(DeviceIdentity::generate());
        a.apply_membership_op(&b.own_join_op()).unwrap();
        b.apply_membership_op(&a.own_join_op()).unwrap();
        b.epoch = a.current_epoch().cloned();

        let c = DeviceIdentity::generate();
        let c_op = stash_crdt::self_signed_join(&c);
        a.apply_membership_op(&c_op).unwrap();

        let (_token, envelope) = a.seal_for(b.device_id(), &LogEntry::Membership(c_op)).unwrap();
        let event = b.open_from_mailbox(now(), &envelope).unwrap();
        assert!(matches!(event, InboundEvent::MembershipApplied));
        assert!(b.is_active_member(&c.device_id()));
    }

    #[test]
    fn add_attachment_then_get_plaintext_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = Engine::new_genesis_with_storage(DeviceIdentity::generate(), dir.path()).unwrap();

        let op = engine
            .add_attachment(now(), "image/png", "image/png", b"fake png bytes")
            .unwrap();
        let id = item_id_of(&op);

        let item = engine.get_item(&id).unwrap();
        assert!(item.inline_payload.is_empty(), "attachment items carry no inline payload");
        let attachment = item.attachment.as_ref().unwrap();
        // AEAD adds a 16-byte Poly1305 tag, so ciphertext is always longer.
        assert_eq!(attachment.size_bytes, b"fake png bytes".len() as u64 + 16);

        let plaintext = engine.get_attachment_plaintext(&id).unwrap().unwrap();
        assert_eq!(plaintext, b"fake png bytes");
    }

    #[test]
    fn add_attachment_without_storage_is_refused() {
        let mut engine = Engine::new_genesis(DeviceIdentity::generate());
        assert!(matches!(
            engine.add_attachment(now(), "image/png", "image/png", b"bytes"),
            Err(AttachmentError::NoBlobStore)
        ));
    }

    #[test]
    fn attachment_from_a_peer_with_no_local_blob_yet_is_blob_missing() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = Engine::new_genesis_with_storage(DeviceIdentity::generate(), dir.path()).unwrap();

        // Simulate receiving a LOG_PUSH item referencing a blob this device
        // hasn't fetched over the mailbox/LAN transport yet.
        let id = new_item_id();
        let ts = 1; // arbitrary HLC value — irrelevant to what this test checks
        engine.apply_remote_item_op(
            now(),
            ItemOp::Add(StashItem {
                item_id: id,
                created_at: ts,
                modified_at: ts,
                content_type: "image/png".to_string(),
                inline_payload: Vec::new(),
                attachment: Some(AttachmentRef {
                    blob_id: [9u8; 32],
                    size_bytes: 100,
                    blob_key: [1u8; 32],
                    mime_type: "image/png".to_string(),
                }),
            }),
        );

        assert!(matches!(
            engine.get_attachment_plaintext(&id),
            Err(AttachmentError::BlobMissing)
        ));
    }
}
