# Stash

Stash is an end-to-end encrypted personal sync protocol optimized for atomic items (text, links, notes, images, and single files). Attachments have no size cap, but each is encrypted and transferred in one piece (section 4). It unifies local peer-to-peer discovery on trusted networks with blind, ephemeral store-and-forward mailboxes for asynchronous cross-network transfer.

> **Core Principle:** State is a personal append-only event log; small content is inlined; media blobs are ephemeral single-shot ciphertexts; and untrusted mailboxes decouple devices across time.

---

## 1. System Architecture

The protocol separates atomic item metadata from out-of-band binary attachments. It removes hierarchical file trees, chunking, and swarming meshes.

```
                    ┌─────────────────────────────┐
                    │       Item Event Log        │
                    │   (LWW map + tombstones)    │
                    │  Text, Links, Markdown, Ref │
                    └──────────────┬──────────────┘
                                   │ references (if > 64 KB)
                                   ▼
                    ┌─────────────────────────────┐
                    │      Local Item Store       │
                    │  (Encrypted Blobs / Media)  │
                    └──────────────┬──────────────┘
                                   │ sync transport
                                   ▼
                    ┌─────────────────────────────┐
                    │      Transport Engine       │
                    ├──────────────┬──────────────┤
                    │ LAN Direct   │ mDNS / TCP   │
                    │ Mailbox Sync │ Blind S&F    │
                    └──────────────┴──────────────┘

```

| Layer | Component | Functionality | Storage Durability |
| --- | --- | --- | --- |
| **Log Plane** | Replicated Item Log | Last-write-wins map of atomic item records, with tombstones for deletions. | Persistent (Local) |
| **Payload** | Local Store | Small inlined items or single-shot encrypted media blobs. | Persistent (Local) |
| **Transport** | LAN / Blind Mailbox | Direct TCP between devices found over mDNS, or blind, short-TTL HTTP mailboxes. | Ephemeral (the relay's retention, 7 days by default) |

---

## 2. Security & Envelope Model

Intermediate relays and mailboxes are completely untrusted. All transfers use Authenticated Encryption with Associated Data (AEAD: ChaCha20-Poly1305) and asymmetric signatures (Ed25519).

```
       Device Identity                         Encrypted Wire Envelope
┌───────────────────────────┐         ┌───────────────────────────────────────┐
│ DeviceIdentity {          │         │ WireEnvelope {                        │
│   device_id: H(pub_key),  │         │   mailbox_token: BlindToken,          │
│   ed25519_public: ...Pub, │         │   epoch: UInt64,                      │
│   ed25519_private: ..Sec, │         │   nonce: Fixed12ByteNonce,            │
│   x25519_public: ....Pub, │         │   ciphertext: AEAD(SignedEntry {      │
│   x25519_private: ...Sec, │         │     sender_id, entry, signature }),   │
│ }                         │         │ }                                     │
└───────────────────────────┘         └───────────────────────────────────────┘

```

* **Dual Keypairs:** `DeviceIdentity` carries an Ed25519 keypair (identity/signing) and a separate X25519 keypair (kept distinct rather than converted from Ed25519, to avoid mixing signing and Diffie-Hellman key material). The X25519 keypair is used only for per-device epoch-key wrapping — see section 9.
* **Tamper Proofing:** Modifying any byte causes AEAD decryption or signature verification to fail; tampered frames are discarded immediately.
* **Sign, then encrypt:** the sender and its Ed25519 signature travel inside the ciphertext. The signature covers the entry, the sender, the `mailbox_token` and the epoch, so a member that opens an envelope can't seal it again for another member as the sender's.
* **Blind Addressing:** The `mailbox_token` is derived via HMAC, and no envelope carries a device id in clear, so relays and anyone on the LAN cannot identify devices or see who talks to whom. Control tokens are pairwise (section 9.6), and pairing by code on the relay is sealed under a secret from the request (section 6).

$$\text{mailbox\_token} = \text{HMAC-SHA256}(\text{GroupKey}, \text{"mailbox:"} \mathbin{\Vert} \text{DeviceID} \mathbin{\Vert} \text{Epoch})$$



---

## 3. Data Schema & Item Inlining

An item works like an email: optional text plus zero or more attachments. Text up to 64 KB is embedded in the encrypted log payload; longer text is stored as an attachment instead. Files of any size travel as attachment pointers; how they reach the relay depends on their size (section 4). Defined in `core/schema/src/lib.rs`, encoded with postcard.

```protobuf
message StashItem {
  bytes item_id                   = 1; // UUID v7 (Time-sortable)
  uint64 created_at               = 2; // packed Hybrid Logical Clock, see section 5
  uint64 modified_at              = 3; // packed Hybrid Logical Clock, not a raw wall-clock read — see section 5
  string text                     = 4; // at most 64 KB; the only field an edit changes
  repeated Attachment attachments = 5; // fixed once sent
  optional bytes group_id         = 6; // items with the same id are shown and handled together
  optional uint64 expires_at      = 7; // wall-clock ms; every device drops the item after it
}

message Attachment {
  string name              = 1; // original file name
  string mime_type         = 2;
  uint64 size_bytes        = 3; // plaintext size
  bytes blob_id            = 4; // BLAKE3(ciphertext)
  bytes blob_key           = 5; // 256-bit symmetric AEAD key
  optional bytes preview   = 6; // ThumbHash of an image or video, ~25 bytes
}

```

* **Derived kind:** The kind isn't stored. Text only is a note, a bare http(s) URL is a link, and an item with attachments takes their shared kind (image, video, audio, PDF), or "file" when they differ. Kind filters match an item if any of its attachments has that kind.
* **Edits:** Attachments are fixed once sent, so an edit only replaces `text`, and LWW on the whole item (section 5) stays correct.
* **Groups:** There is no group record. Items sharing a `group_id` form a group, so LWW stays per item and nothing has to exist before the first member. A group's name is a separate `ItemOp::NameGroup`, last write wins per group id; an empty name falls back to the first item. Searching a group's name finds its items.
* **Ephemeral items:** `expires_at` is fixed once sent, so an edit can't change it and LWW can't undo it. Each device removes expired items on its own (text, blobs, thumbnails, search entries, and the stored `Add` ops), so no message is sent for it. An `Add` that is already expired on arrival is dropped, so a stale peer or replay can't bring the item back. It is meant for things you don't want to keep, not secrets: like disappearing messages elsewhere it relies on well-behaved devices, and nothing stops a copy. The relay can't see `expires_at` and relies on its own bounded queues.
* **Versioning:** `PROTOCOL_VERSION` in `core/schema` is bumped on every breaking change to what devices send each other; golden tests pin the encodings. Every payload that leaves a device (relay mailbox, control channel, pair response, direct frames, and the pairing QR or pasted text) starts with it as four big-endian bytes, so a device on another version can say why it can't read a message instead of failing to decode it. Such messages are dropped and counted as `incompatible` in the sync summary, and pairing across versions fails with an error naming both versions. Local item databases carry their own format version and are reset, not migrated, when it changes. The app shares the workspace version (CI checks `pubspec.yaml` against it); the relay has its own, logged at startup together with its protocol version. Neither is bumped by hand: release-please (`.github/workflows/release.yml`) keeps a release PR open on `dev` that bumps them from the commit titles (`feat:` minor, `fix:`/`perf:` patch while on 0.x), and merging it tags `app-v*`/`relay-v*`. A `PROTOCOL_VERSION` bump goes in a `feat!:` commit. The relay only counts commits under `server/`, so a core change it depends on needs one there too. Build numbers aren't committed; `just build-app` uses the commit count.

---

## 4. Attachment Split-Payload Flow

For media files, the binary blob is encrypted with an ephemeral single-use key and stored temporarily on the mailbox. The key travels exclusively inside the end-to-end encrypted item log.

```
1. [Device A] ──(Generates Key K)──► Encrypts Blob Locally
2. [Device A] ──(Uploads Encrypted Blob)──► [Blind Blob Store (TTL: 7d)]
                                                    │ (Returns blob_id)
3. [Device A] ──(Emits Item {blob_id, Key K})──► [Mailbox Queue] ──► [Device B]
                                                                        │
4. [Device B] ──(Fetches Ciphertext via blob_id) ◄──────────────────────┘
5. [Device B] ──(Decrypts locally using Key K)

```

* **No Swarm Overhead:** Single-shot HTTP PUT/GET operations replace complex chunking networks.
* **Chunked Encryption:** A blob is an 8-byte header, `stash c1`, then the file in 64 KiB chunks, each sealed with ChaCha20-Poly1305 under the attachment's key. A chunk's nonce is its index and whether it is the last one, which is always shorter than the rest, possibly empty, so a reordered, truncated or extended blob fails to open. Staging, uploading, downloading, LAN transfers and opening all stream through the blob store a chunk at a time, on the device and on the relay, so memory use doesn't grow with the file. `blob_id` is still BLAKE3 of the whole blob, hashed while it's written. Blobs from before `PROTOCOL_VERSION` 5, one AEAD over the whole file, have no header and still open, whole (`core/engine/src/attachments.rs`, `core/crypto/src/chunked.rs`).
* **Storage Footprint:** Attachments expire from the relay after its blob retention (7 days by default).
* **Upload Limit:** A blob goes to the relay with its item only up to a limit: the lower of a setting on the sending device (20 MB by default) and the largest blob the relay reports (100 MB by default). The item itself always syncs right away. There is no hard cap on attachment size.
* **On Demand:** A larger blob travels over the LAN when devices are near (section 6). Over the relay, a device that opens an attachment neither a nearby device nor the relay has sends `BLOB_WANTED` to every member. A member that has the blob uploads it then, whatever its size, unless the relay already has it or refuses it. The asking device fetches it on a later sync, and asks again after 5 minutes without it. So a large attachment isn't time-decoupled: a device that has it must be online after another asks. Thumbnails never ask.
* **Repair:** The same request brings back a blob the relay dropped (retention, restart, quota).
* **Location:** The app shows where each attachment is: on this device, on the relay (asked with `HEAD /blob/<id>`), or only on another device.
* **Relay Settings:** Retention, mailbox persistence and the size limits are settings of each relay, reported by `/health`. A relay may not keep what it reports, so devices use these values to be efficient and to tell the user, never for correctness.

---

## 5. Conflict-Free State Management (LWW map)

Items are a map from item id to its newest version, Last-Write-Wins (LWW) on `modified_at`, with permanent tombstones. It is not an OR-Set: every add mints a fresh id, so there is no add/remove race on one id, and a removed id never comes back, whatever a late edit's timestamp (`core/crdt/src/items.rs`).

```
        ITEM_ADD                                   ITEM_REMOVE
┌─────────────────────────────┐           ┌─────────────────────────────┐
│ • Emits Item with UUID v7.  │           │ • Emits Tombstone(item_id). │
│ • Added to local active set.│           │ • Purges local inline data. │
│ • Appended to sync queue.   │           │ • Propagates deletion tag.  │
└─────────────────────────────┘           └─────────────────────────────┘

```

* **No Directory Cycles:** Items are addressed by stable ID, avoiding recursive folder conflict resolutions.
* **Tombstones:** Deletion tombstones are kept forever. Dropping one is only safe once every member has it, or a stale device could bring the item back. Digests (section 6) can show that, but nothing uses them for it yet.
* **Whole-item LWW:** The newer `modified_at` wins the whole item. Two edits with the same timestamp are settled by comparing the encoded items, so every replica picks the same one.
* **Clock Skew Safety:** `modified_at` is a Hybrid Logical Clock value, not a raw Unix timestamp — a device with clock skew or a wrong RTC can no longer silently and permanently win or lose every future LWW conflict. It is packed as `(physical_ms: 48 bits | logical: 12 bits | device_id_low_bits: 4 bits)` inside the existing `uint64 modified_at` field (section 3), so the wire schema's shape doesn't change — only how the field is generated (`physical_ms` still tracks wall-clock time so LWW stays roughly "latest edit wins" for humans; `logical` guarantees strict per-device monotonicity even under clock rollback) and compared (lexicographic on the packed tuple, not on `physical_ms` alone). A remote timestamp more than an hour ahead of the local wall clock pulls the clock only to that bound, so one device with a far-future clock can't drag the others there, and the clock stays at its last value at the top of the 48-bit range instead of overflowing. Implemented in `core/crdt/src/hlc.rs` (`HlcClock::next`/`observe`); `ItemLog::apply_add` (`core/crdt/src/items.rs`) resolves LWW on `modified_at` and breaks a tie on the encoded item, so every replica converges on the same winner even when two edits carry the same timestamp.
* **Far-future edits:** bounding the clock doesn't stop the edit itself: a version stamped a day ahead would still win LWW against every edit until then. So a device that receives a version more than an hour ahead of its own clock records an `ItemOp::Retime { item_id, of, at }`, with `at` its wall clock (not its HLC, which an earlier edit from ahead may have pulled up to the bound), and sends it to every member. A version counts as the earliest `at` any member gave it, and LWW compares those times, so an edit made after the retime wins everywhere, including on the device whose clock is wrong. Retimes are a grow-only set and the minimum doesn't depend on order, so replicas still converge. Since a retime can make the current version lose to one it once beat, the engine then picks again from every version in its append-only item store (in memory without one), and on open it applies the stored retimes before the rest. Retimes travel with their item: a LAN catch-up sends them first, an `ITEMS_WANTED` answer includes those of versions stamped later than the current one counts as made (the only ones that could beat it), and a member whose `ID_LIST` shows a version this device retimed is sent the item and those retimes, as many items per round as an `ITEMS_WANTED` request. Digests hash versions, not retimes, so two devices on the same version can disagree on its retime unnoticed; that only matters once it changes which version wins, and then their digests differ and repair runs. Group names don't get retimes; a far-future name wins until its time.

---

## 6. Multi-Tier Transport Flow

Stash minimizes connection latency by checking local interfaces before falling back to store-and-forward routing.

```
                  ┌───────────────────────────────┐
                  │  1. Local Network Discovery   │
                  │     (mDNS / TCP Direct Sync)  │
                  └───────────────┬───────────────┘
                                  │ (unreachable / remote)
                                  ▼
                  ┌───────────────────────────────┐
                  │  2. Ephemeral Blind Mailbox   │
                  │      (HTTP Poll Queue)        │
                  └───────────────────────────────┘

```

1. **Local Sync (Zero Internet / Ultra-low Latency):** Devices advertise `_stash._tcp` over mDNS and sync over plain TCP connections (`core/engine/src/direct.rs`).
2. **Mailbox Queue (Asynchronous Remote Sync):** If devices are separated by NAT or offline at different times, messages and small encrypted blobs drop into the ephemeral mailbox, which each device polls every 15 seconds while background sync is on. The mailbox keeps a message for the relay's retention (7 days by default) and at most 256 per device, and a pull empties it. A pull needs only the token, so knowing a token is what lets a device read or empty its mailbox. A device pulls its control tokens, this week's and last week's per other member, in one `POST /pull`.

Routing is per recipient: each envelope goes to a member over the LAN when it's nearby and signs for it, through the relay if the member polls it, and is held for the member otherwise (`Session::deliver`). With no relay, a stash syncs whenever its devices share a network.

* **Transports:** each device tells the others which transports it uses, `LogEntry::Transports` (LAN on or off; relay none, configured or polling), over the control channel, so members on another epoch can still open it. It goes out when the settings change, after joining, in every catch-up, and back to a member whose announcement changed something. Members keep the newest per device across restarts. A relay is a dead end for a member that doesn't poll it, and a rotation left there could strand it on an old epoch, so sends to it are held, in memory, until it shows up on the LAN or starts polling. A member that has a relay but doesn't poll still gets them there too, for a manual sync. Held items don't count as synced. A member that never announced, say on an older version, is taken to poll. Pausing in the background announces nothing: the mailbox is still read on resume.

* **Presence:** the advert's TXT record carries only `HMAC(lan_key, "presence:" ‖ device_id ‖ epoch ‖ hour)`, with `lan_key = HKDF(epoch_secret, "stash-lan")`. Members match it against every member's token for this hour and the ones either side, to allow for clock skew, under the current epoch and the one before it, so a member that missed the last rotation is still found and caught up; every address in the advert is tried, IPv4 first; anyone else sees bytes that change every hour and every epoch. The instance name is random per run. mDNS reports an advert only once, so one that matches no member is kept and checked again when membership or the epoch changes, e.g. right after joining.
* **No TLS:** frames are the same sealed, signed envelopes the relay carries, so the connection adds no confidentiality or authenticity of its own. Unknown senders are rejected when the envelope is opened.
* **Delivery ack:** anyone can replay an advert with their own address. So a connection is one exchange: the sender writes its frames and closes its side, and the receiver opens each frame as it arrives and, only if every one applied, answers with an HMAC-SHA256 over all of them, under a key derived from its and the sender's X25519 keys, so only those two can make or check it and an onlooker with members' public keys can't tell which device answered. The first frame it can't open, for example from a stranger or an epoch it hasn't caught up to, ends the connection without an ack, so the envelope also waits in the relay mailbox. So does going past 4 MiB per frame, 16 MiB or 4096 frames per connection, or 30 seconds; at most 8 connections are served at once, and more are dropped. The sender counts the delivery only if the intended member acked it, and otherwise uses the relay and passes over the peer for 30 seconds. The ack key is pairwise, not tied to the epoch, so it also works between devices on different epochs, which is when rotations and catch-up messages travel.
* **Catch-up:** when a member appears on the network, each side sends its transports, its whole membership history and the current epoch wrapped for that member (control frames, applied first, so a member that missed a rotation can open the rest), then every item, removal and group name, in deliveries of about 256 KiB, each acked. Then it resends its unsent membership messages and unsynced items. The full set goes over the LAN only, never to the relay, where devices reconcile instead (next point). A member whose delivery failed is caught up again once its cooldown runs out, when it's found again, when this device moves to a new epoch, or on "Sync now".
* **Reconciliation over the relay:** the relay is lossy. It drops messages that are older than its retention or more than a mailbox holds, and a device that moved to a new epoch never reads its old mailbox again. So devices repair themselves, and a lost message only delays convergence until the next digest:
  * **Digest.** Each device sends every member a `DIGEST` when it starts syncing and then every 30 minutes, or every third of the relay's mailbox retention if that is shorter (from `/health`, at least every minute), and after a sync by hand that brought something. It holds the sender's epoch number, a hash over its membership history, a hash over its group names, and one hash per bucket over `(item_id, modified_at)` of the items and the ids of the removals in it. An item's bucket is the 30 days its id was made in (ids are UUID v7), so old buckets stop changing. Expired items are left out. Devices that hold the same exchange nothing else. A bucket that matches also releases what the receiver held for the sender in it: the sender has those items, say from the copy left on the relay for a member that doesn't poll, so they count as synced even if it never shows up on the LAN.
  * **Control channel.** Digests, id lists and requests travel on the control channel (section 9.6), so they reach a member on another epoch and aren't pushed out by a burst of items. A member that sees a lower epoch in a digest answers with its membership history and the current epoch secret wrapped for the sender (`EPOCH_CATCHUP_RESPONSE`), if the sender is still a member. One that sees another membership hash answers with its history.
  * **Repair.** Items are only compared between members on the same epoch. For each bucket whose hash differs (at most 16 per digest, newest first), the receiver sends an `ID_LIST`: the ids it holds there with their versions, in lists of at most 2000 that each say which id range they cover. The other side compares, asks for what it lacks with `ITEMS_WANTED`, and sends its own list back if it holds something the first one lacks. Requests are small batches: at most 64 ids, or a quarter of what the relay's mailboxes hold if that is less. The next batch goes out when the last one has arrived, or after 2 minutes. Each id is answered with the item (and its retimes, section 5) or its removal as an ordinary `LOG_PUSH`. Group names that differ are all sent again.
* **Blobs:** a device opening an attachment it doesn't have asks nearby members first (`BlobRequest`, answered in 1 MiB chunks), then the relay. If neither has it, it asks every member to upload it (`BLOB_WANTED`, section 4). The blob store is content-addressed, so wrong bytes never land under the requested id.
* **Nearby pairing** (`core/session/src/nearby.rs`): a device on the join screen advertises a separate service, `_stash-pair._tcp`, with the name it suggests (unverified) and its own listener. A member on the invite screen browses for it and connects. On that one connection (`PairFrame`):
  1. The inviter sends a commitment `HMAC("stash-pair-commit", inviter_join ‖ nonce_i)`.
  2. The joiner answers with its join and `nonce_j`.
  3. The inviter reveals its join and `nonce_i`, which the joiner checks against the commitment.
  4. Both show `HMAC("stash-pair-code", inviter_join ‖ joiner_join ‖ nonce_i ‖ nonce_j)` as a 6-digit code. The commitment keeps an impersonator from choosing keys after seeing the other side's nonce until the codes collide, so it gets one guess in a million.
  5. The joiner's user confirms (`Confirm`), the inviter's user confirms, and only then does the inviter admit the device and send `Accept`: the pair response, plus its relay URL and passphrase encrypted to the joiner's X25519 key.
  6. The joiner applies the response only if it comes from the join it saw revealed, then answers `Done`.

  A cancel or a closed connection at any step admits nothing. Each side gives the users two minutes, and a joiner that's already pairing answers `Busy`.
* **Pairing by code** (`core/session/src/code_pairing.rs`): the joiner shows a request code (QR or text): its join, a random secret, its relay URL, the name it suggests and when the code was made. Each code has its own secret, and the joiner shows a fresh one every 10 minutes. The joiner keeps each secret, sealed at rest, across restarts until it joins, and stops answering to it 15 minutes after making it, whatever a copy of the code claims; a member also refuses a code whose time is more than 15 minutes off its own. What follows depends on whether the two are on one relay:
  * **One relay:** the same exchange as nearby pairing, steps 1 to 6, through two relay mailboxes instead of a connection (`core/session/src/pair_link.rs`). Their tokens and keys come from the secret, one per direction, so only who saw the code can find or read them. Each frame carries the inviter's attempt id, so frames left from an earlier try are ignored, and the joiner starts on the newest commit. The inviter also refuses a joiner other than the one in the code. Nothing is admitted until both users confirmed the code.
  * **Different relays, or none:** or when the joiner can't reach the relay after all, say without its passphrase, the member admits the device right away and shows a response code: the pair response and its relay, with the passphrase, sealed under a key from the secret (`PairCode`). Both codes go screen to screen, which is what tells each side it has the right device, and the response code is useless without the request it answers.

---

## 7. Protocol Message Matrix

| Classification | Opcode | Description |
| --- | --- | --- |
| **Membership** | `PAIR_REQUEST` / `_RESPONSE` | Establishes shared group secrets after both users compared a 6-digit code: over a direct connection (nearby pairing) or through the relay (pairing by code), see section 6. The request carries the joiner's self-signed join, a random secret and when it was made. Between devices on different relays the response is a code the joiner scans instead, sealed under the secret. |
|  | `EPOCH_ROTATE` | Broadcasts a fresh epoch secret after a membership change, individually wrapped (X25519 ECDH) per remaining device. Double-delivered — regular channel *and* every recipient's control token. The regular copy is sealed under the new epoch, so only the control copy brings a member there. See sections 9 and 9.6. |
|  | `EPOCH_CATCHUP_RESPONSE` | A fresh per-device wrap of the *current* epoch secret, sent unasked to a member that missed a rotation: over the LAN in a catch-up, or over the relay when its `DIGEST` shows an older epoch. Travels over the control channel, see section 9.6. |
| **Sync Log** | `LOG_PUSH` | Pushes one signed, encrypted envelope to a member's mailbox: an item mutation (add, edit, deletion, group name, retime) or a membership change. |
|  | `DIGEST` | Hashes over what the sender holds, sent to every member now and then over the control channel. See section 6. |
|  | `ID_LIST` | The ids and versions the sender holds in one bucket, in answer to a digest that differs. |
|  | `ITEMS_WANTED` | Asks for a few items by id. Answered with `LOG_PUSH`. |
| **Blob Storage** | `BLOB_PUT` | Uploads an encrypted binary attachment, kept for the relay's blob retention. Nothing deletes it earlier. |
|  | `BLOB_GET` | Fetches an encrypted blob by its `blob_id`. |
|  | `BLOB_WANTED` | Sent between devices, in the item log's channel: asks members that have a blob to upload it to the relay. See section 4. |

---

## 8. Invariant Guarantees

* **Zero Relay Plaintext:** Intermediate mailboxes hold no plaintext, file titles, URLs, unencrypted media or device ids.
* **Time-Decoupled Delivery:** Device A can add a link or photo, immediately turn off, and Device B will pull and decrypt the item upon booting hours later, within the relay's retention. An attachment over the upload limit is the exception: a device that has it must be online after B asks (section 4).
* **Bounded Infrastructure Cost:** The relay only holds recent sync queues and expiring binary blobs; persistent multi-terabyte storage servers are completely eliminated.

---

## 9. Group Membership & Epoch Key Rotation

There is no admin, leader, or trusted relay, which splits group management into two
genuinely different problems: agreeing on *who* is in the group (easy — it's just
another CRDT) and *excluding* a removed device from future key material (hard — a
removed device saw every membership event up to and including its own removal, so
anything derivable purely from that public log is also derivable by the device you
just removed).

### 9.1 Membership convergence (no consensus needed)

A small `MembershipLog` — a set of `(device_id, ed25519_public, x25519_public)` in which a removal is final, so a removed device can't rejoin under the same identity —
replicates through the same `LOG_PUSH` machinery as the item log, and is repaired by the same digests (section 6/7).
Any device can emit a signed `DeviceJoin` or `DeviceLeave`. This converges the same way
the item log does; no rotation logic is needed just to agree on membership.

* **Joining through any member:** `PAIR_RESPONSE` carries the inviter's full membership
  history (every signed join, then the leaves in order), so a new device knows every
  member, not just the one that invited it.
* **Identity binding:** a join counts only if its device id is the SHA-256 of its signing
  key, so nobody can claim another device's id with keys of their own. The first join for
  an id stands: a later one with other keys is refused.
* **Missed joins:** an envelope from a sender that isn't a member yet is accepted only if
  it decrypts under the current epoch and carries that sender's own self-signed join.
  Holding the epoch secret means some member admitted it; this device just missed the join.
* **Removal is permanent:** removed device ids are kept, so a late or replayed join can't
  bring a device back. Rejoining takes a reset, which gives a new identity. The remover
  also sends the leave and the rotation to the removed device's control token (section
  9.6), so it learns it was removed instead of silently going stale.
* **Leaving on its own:** a device that leaves sends a leave naming itself, then resets.
  It can't rotate the epoch it leaves, since the others drop a rotation from a sender that
  is no longer a member. The remaining member with the lowest device id rotates instead
  when the leave reaches it, so only one does.

**Limitation — flat, unilateral admission:** `DeviceJoin` is self-attested (a device
signs its own identity as proof of key possession) and any active member's copy of the
log accepts it unconditionally — there is no invitation list, ACL, or second-member
confirmation checked at this layer. In practice this is safe against an outside
attacker, because a `DeviceJoin` can only reach a device's `MembershipLog` sealed under
a `content_key` derived from the current `epoch_secret` (section 9.2), which only a
current member possesses. But it does mean *any single active member — if malicious or
compromised — can unilaterally admit an arbitrary device into the group*, with no
consent or notice from anyone else beyond the resulting `DeviceJoin` eventually showing
up in their own log. This is a deliberate consequence of "no admin, no consensus"
(matches the removal side's lack of quorum — section 9.3), reasonable for a handful of
one person's own devices, but it does not scale to "trust some members more than
others" or multi-person groups without an additional admission-control layer on top.

### 9.2 Key exclusion (needs fresh, asymmetrically-delivered secrets)

Excluding a removed device requires randomness that only ever reaches the devices that
remain. Whoever performs a removal is responsible for generating and distributing the
next epoch's secret:

```
Device R (removes C)
   │
   ├─ generates fresh epoch_secret (random, 256-bit)
   ├─ for each remaining device D in {A, B, R}:
   │     wrap[D] = AEAD_Seal(
   │                 key = HKDF(X25519(R.priv, D.x25519_pub), "stash-epoch-wrap" ‖ R.x25519_pub ‖ D.x25519_pub),
   │                 pt  = epoch_secret)
   ├─ signs EPOCH_ROTATE { epoch = N+1, leaves = [every removal R knows, C's last], wraps = {A: wrap[A], B: wrap[B], R: wrap[R]} }
   └─ appends to the log, propagates like any other entry (LAN direct or mailbox)
```

The rotation carries the signed removals themselves, and a receiver applies them before
anything else. A member that was offline for the removal therefore learns of it from the
same message that moves it to the new epoch, and drops whatever `C` sends it afterwards.
Without that, `C` could answer such a member with a rotation or catch-up of its own and
pull it onto an epoch only `C` controls. A leave inside a rotation also counts if its
remover has been removed since, so the order in which a device hears of two removals
makes no difference.

The wrap key takes both public keys, sender first, so the two directions of a pair use
different keys and a wrap can't be handed back to its sender as the other's. The same
holds for the control channel (section 9.6).

`C` receives the `EPOCH_ROTATE` event same as everyone — hiding control-plane metadata
from a removed device is not a goal — but has no `wrap[C]` entry and cannot derive
`epoch_secret` from the others' ciphertexts. `C` is cryptographically excluded from
epoch `N+1` onward, even though it can observe that a rotation happened.

`epoch_secret` itself is never used directly. Two subkeys are derived via HKDF with
distinct context labels, so a mailbox-token computation can never leak anything usable
against content AEAD, or vice versa:

* `content_key = HKDF(epoch_secret, "stash-content")`
* `mailbox_key = HKDF(epoch_secret, "stash-mailbox")` — `mailbox_token` (section 2) becomes
  `HMAC-SHA256(mailbox_key, "mailbox:" || DeviceID || Epoch)`.

### 9.3 Concurrent rotations

Membership churn in a personal-device group is rare, so this favors simplicity over
throughput rather than attempting an atomic multi-way commit (à la MLS/TreeKEM). If two
devices concurrently remove two different peers, both `EPOCH_ROTATE` events carry the
same epoch number and different secrets. A device that sees both
(`Engine::apply_epoch_rotation`):

* applies the removals of both;
* keeps the lower of the two secrets, so everyone in both rotations is on the same one
  again and can keep syncing;
* knows that secret was wrapped for a device the other rotation removed. The remaining
  member with the lowest device id therefore rotates once more, to an epoch wrapped only
  for the members left. The same member rotates after a device leaves on its own, and
  whenever a rotation that didn't move it brings a removal it hadn't heard of.

A second copy of a rotation (same epoch, same secret) and an older one change nothing.
Given expected group sizes (a handful of personal devices) this costs one extra round
of wraps.

**Limitation — mutual removal:** if two members remove *each other* at once, each
remaining device follows whichever removal it hears first, and the group splits.
Letting a removed device's removals count would let a lost device take revenge on the
one that removed it, so this stays first-come.

**Limitation — no quorum on removal, symmetric power:** any active member can call
`initiate_rotation` and evict any other active member unilaterally — there is no
majority vote, no "harder to compromise" device, and no way for the remaining members to
require agreement before a removal takes effect. Combined with 9.1's admission model,
every member has equal, independent power to both add and remove any other member;
the protocol treats all devices as equally trusted by construction.

### 9.4 Self-healing catch-up

A device that was offline during a rotation, or joins after one, wasn't a wrap
recipient and can't compute `epoch_secret` from history. It doesn't ask for it: it
can't know it's behind. Any member that holds the current epoch and notices sends it a
fresh wrap targeted at its key:

```
Device D (on epoch N-1)                   Any peer P holding epoch N
        │  DIGEST(epoch N-1, ...)
        ├───────────────────────────────────────►
        │                                          checks D is active per MembershipLog
        │  membership history,                     (sends nothing if D was removed)
        │  EPOCH_CATCHUP_RESPONSE(wrap[D])
        ◄───────────────────────────────────────┤
```

Over the LAN the same goes out unasked in every catch-up (section 6). `D` ignores a
wrap for an epoch that isn't newer than its own.

This makes rotation delivery itself store-and-forward-friendly: `EPOCH_ROTATE`'s wraps
are only a snapshot at rotation time, but any active member can re-mint a wrap for any
other active member.

Getting the digest and the response there at all, though, needs its own channel — see
section 9.6. It is *not* "the same way a device catches up on the item log": a device
missing an epoch can't seal anything under a `content_key` it doesn't have, and can't
even compute the `mailbox_token` a peer would address a regular message to, since both
are derived from the epoch it's trying to recover in the first place.

### 9.5 What this does and doesn't buy you

* **Does:** content encrypted under epoch `N+1` is unreadable by a device removed at
  epoch `N+1`, even though it's still watching the (unencrypted-metadata) control-plane
  traffic.
* **Doesn't:** un-share anything the removed device already decrypted before removal —
  consistent with the local-deletion-vs-shared-removal split in readme.md; revocation is
  forward-only, not retroactive.
* **Doesn't:** protect against a removed device that was secretly re-added under a new
  identity by a colluding remaining member — key exclusion is only as good as the humans
  deciding who to remove.
* **Doesn't:** give forward secrecy for a device that stays in the group. Any
  long-lived member retains every `epoch_secret` it ever held (needed to decrypt
  historical content, per the append-only-log model in section 1), so compromising that
  device leaks everything it has ever synced, not only current-epoch traffic — this is a
  strictly larger exposure than the "removed device" case above, not a smaller one.

### 9.6 The Control Channel

Section 9.4 elided a real problem: a device offline for a rotation can't just "catch up
the moment it reconnects" over the regular path, because the message that would tell it
a rotation happened is itself sealed under the new epoch's `content_key` and addressed
to the new epoch's `mailbox_token` — both things a device stuck on the *old* epoch
cannot compute. The rotation announcement, and any catch-up response, are
therefore unreachable to exactly the device that needs them, by construction. Missing
one rotation while offline — the normal case for a phone with Wi-Fi off, not an edge
case — would otherwise mean permanent, silent lockout with no path back except a full
re-pair.

The regular copy doesn't help either: the initiator has already moved on when it seals
it, so that copy is under the new epoch and addressed to the new mailboxes, which no
other member can open or find before it has the rotation. It is redundant today.

The fix is a second address per pair of devices and direction that doesn't depend on
the epoch, only on the week, $p = \lfloor t / 7\,\text{days} \rfloor$:

$$\text{control\_key}_{S \to R} = \text{HKDF}(\text{X25519}(S, R), \text{"stash-control-token"} \mathbin{\Vert} S_{pub} \mathbin{\Vert} R_{pub})$$

$$\text{control\_token}_{S \to R}(p) = \text{HMAC}(\text{control\_key}_{S \to R}, \text{"stash-control-period"} \mathbin{\Vert} p)$$

Only `S` and `R` can compute it, from their long-term X25519 keys: no epoch secret
required, which is exactly why it works when nothing else does. A removed device can
only compute the tokens of pairs it was part of, which nobody reads any more, and the
relay and the LAN can compute none. A sender uses this week's token. A device pulls
this week's and last week's per other member, in one request, so what waited on the
relay over a week boundary still reaches it; anything older is past the relay's
default retention, and digests repair the rest. An envelope is matched against last
week's, this week's and next week's tokens, so a sender whose clock is a little ahead
is still recognised. The token tells the recipient who sent the envelope, so a `ControlEnvelope`
carries no sender id.

`EPOCH_ROTATE` is now **double-delivered**: once over the regular per-epoch channel,
and once to every member's control token,
as a durable breadcrumb a reconnecting device finds by polling its control tokens —
which, unlike its regular mailbox token, it can *always* compute, however far behind it
has fallen. If the relay dropped that breadcrumb too, the device's next `DIGEST` shows
a member that it is behind, and `EPOCH_CATCHUP_RESPONSE` comes back the same way. There
is no other path for these, since the two sides aren't on the same epoch.

Content on the control channel is sealed pairwise (X25519 ECDH between sender and
recipient specifically, same construction as an `EPOCH_WRAP` — see section 9.2), not
under the shared `content_key`. That buys back the signature `WIRE_ENVELOPE` needs: a
successful decrypt is only possible for whoever holds the claimed sender's private key,
so it doubles as authentication with no separate signature field required.

**Necessary trade-off, made knowingly:** a `control_token` can't follow epochs, so it
changes every week instead. Within a week a relay can correlate a pair's
control-channel traffic, across epochs too — unlike a regular `mailbox_token`, which is
fresh every epoch. A relay that watches every pull can also follow a device from one
week to the next, since a pull holds last week's and this week's tokens together; the
tokens are sorted, so the request doesn't say which belong to one pair, but which of
them messages arrive on can. What the weekly change limits is a relay or its logs looked
at later, or with a gap of more than a week: tokens from before the gap don't match
those after it. The relay still never learns
a device's actual identity or any message content, only that "the same pseudonymous
address received control messages more than once." Rotation announcements, transports,
digests and the id lists and requests that follow them pay this cost; the bulk of traffic (items, membership) stays on the
fully rotating, unlinkable path.