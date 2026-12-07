//! LAN sync (technical.md section 6): the listener, mDNS presence, the peers
//! found with it, and `deliver`, which sends each envelope over the LAN when
//! its recipient is nearby and acks it, through the relay if it reads
//! that, and holds it for the recipient otherwise.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use stash_engine::direct;
use stash_engine::sync::{SyncError, SyncSummary};
use stash_schema::{BlobId, DeviceId, ItemId, ItemOp, LogEntry, RelayUse, hex};
use stash_transport::{DirectListener, LanPresence, Presence};
use tokio::task::JoinHandle;

use super::{HeldSend, ItemSnapshot, Outbound, Session, SessionError, SessionEvent, SyncPath, now_ms};

/// How long a nearby peer gets to ack a delivery before the relay is used.
const DELIVER_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a connecting peer may take to send everything and close.
const SERVE_TIMEOUT: Duration = Duration::from_secs(30);
/// LAN connections served at once. Past that a connection is dropped, and
/// a member that made it uses the relay.
const MAX_SERVED_CONNECTIONS: usize = 8;
/// How long a blob transfer may stall before trying the next source.
const BLOB_IDLE_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the advert is refreshed: tokens change every hour and epoch.
/// Peers whose cooldown ran out are retried as often.
const ADVERTISE_EVERY: Duration = Duration::from_secs(60);
/// How long a peer that didn't ack a delivery is passed over. It stays
/// known: mDNS may not report it again for a long time.
const FAILED_PEER_COOLDOWN_MS: u64 = 30_000;
/// A catch-up goes out in deliveries of about this size, each acked
/// within `DELIVER_TIMEOUT`, so a large stash doesn't time out.
const CATCH_UP_CHUNK_BYTES: usize = 256 * 1024;
/// Sends held for one member past this drop the oldest. A LAN catch-up still
/// brings it everything.
const MAX_HELD_SENDS: usize = 1000;

/// A member reachable on the LAN right now.
#[derive(Debug, Clone)]
pub(crate) struct Peer {
    /// Every address it advertised, IPv4 first. A desktop also advertises
    /// VPN, WSL or Docker interfaces. The one that last worked goes first.
    addrs: Vec<SocketAddr>,
    /// The mDNS advert it was found by, to drop it when that goes away.
    advert: Option<String>,
    /// When a delivery to it last failed, if it hasn't succeeded since.
    failed_at_ms: Option<u64>,
    /// Which time it was found, so a delivery that started before it was
    /// found again, say at a new port, doesn't count against it.
    found: u64,
}

static FINDS: AtomicU64 = AtomicU64::new(0);
static HELD_SENDS: AtomicU64 = AtomicU64::new(0);

/// How `deliver_to` went.
enum Delivery {
    Sent,
    /// To send once the member can get it. Whether it was left on the relay.
    Held {
        on_relay: bool,
    },
}

impl Peer {
    fn cooling_down(&self) -> bool {
        self.failed_at_ms
            .is_some_and(|failed| now_ms().saturating_sub(failed) < FAILED_PEER_COOLDOWN_MS)
    }

    #[cfg(test)]
    pub(crate) fn new(addrs: Vec<SocketAddr>) -> Self {
        Self {
            addrs,
            advert: None,
            failed_at_ms: None,
            found: FINDS.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Ends a cooldown, for a sync the user asked for.
    pub(crate) fn retry_now(&mut self) {
        self.failed_at_ms = None;
    }
}

/// A running LAN service. Dropping it stops listening and advertising.
pub(crate) struct Lan {
    port: u16,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Lan {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// What the LAN knows about one member, for the devices list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LanStatus {
    pub nearby: bool,
    /// When it was last heard from or reached on the LAN. Since process start.
    pub last_seen_ms: Option<u64>,
}

impl Session {
    /// Starts listening for LAN peers and finding them over mDNS, and tells
    /// the members. Restarts a running service.
    pub async fn start_lan(self: &Arc<Self>) -> Result<(), SessionError> {
        self.start_lan_with(true).await?;
        self.announce_transports_soon();
        Ok(())
    }

    pub async fn stop_lan(self: &Arc<Self>) {
        *self.lan.lock().await = None;
        self.peers.lock().unwrap().clear();
        self.emit(SessionEvent::NearbyChanged);
        self.announce_transports_soon();
    }

    /// `discovery` off leaves only the listener, for tests that add peers by hand.
    pub(crate) async fn start_lan_with(self: &Arc<Self>, discovery: bool) -> Result<(), SessionError> {
        let mut running = self.lan.lock().await;
        *running = None;
        let listener = DirectListener::bind("0.0.0.0:0").await?;
        let port = listener.local_addr()?.port();
        let mut tasks = vec![tokio::spawn(accept_loop(Arc::downgrade(self), listener))];
        if discovery {
            // A network without multicast still serves peers that know the address.
            match LanPresence::start(port) {
                Ok(presence) => tasks.push(tokio::spawn(presence_loop(Arc::downgrade(self), presence))),
                Err(e) => log::warn!("LAN discovery unavailable: {e}"),
            }
        }
        *running = Some(Lan { port, tasks });
        Ok(())
    }

    /// The port LAN peers connect to, if the service runs.
    pub async fn lan_port(&self) -> Option<u16> {
        self.lan.lock().await.as_ref().map(|lan| lan.port)
    }

    pub fn lan_status(&self, device_id: &DeviceId) -> LanStatus {
        LanStatus {
            nearby: self
                .peers
                .lock()
                .unwrap()
                .get(device_id)
                .is_some_and(|peer| !peer.cooling_down()),
            last_seen_ms: self.lan_seen.lock().unwrap().get(device_id).copied(),
        }
    }

    /// Records a member reachable at `addrs`. A member that wasn't nearby
    /// before, or that a delivery failed to, is caught up on what it may have
    /// missed.
    pub(crate) fn peer_found(
        self: &Arc<Self>,
        device_id: DeviceId,
        mut addrs: Vec<SocketAddr>,
        advert: Option<String>,
    ) {
        if addrs.is_empty() {
            return;
        }
        // IPv4 first: it needs no interface scope.
        addrs.sort_by_key(|addr| !addr.is_ipv4());
        let first = addrs[0];
        let peer = Peer {
            addrs,
            advert,
            failed_at_ms: None,
            found: FINDS.fetch_add(1, Ordering::Relaxed),
        };
        // A failed peer is caught up once its cooldown runs out, so finding it
        // again, which clears the failure, takes that over.
        let appeared = match self.peers.lock().unwrap().insert(device_id, peer) {
            None => true,
            Some(old) => old.failed_at_ms.is_some(),
        };
        self.mark_seen(device_id);
        if appeared {
            log::info!("LAN peer found at {first}");
            self.emit(SessionEvent::NearbyChanged);
            let session = Arc::clone(self);
            tokio::spawn(async move { session.catch_up(device_id).await });
        }
    }

    fn peer_lost(&self, device_id: &DeviceId) {
        if self.peers.lock().unwrap().remove(device_id).is_some() {
            self.emit(SessionEvent::NearbyChanged);
        }
    }

    fn advert_gone(&self, advert: &str) {
        let gone: Vec<DeviceId> = self
            .peers
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, peer)| peer.advert.as_deref() == Some(advert))
            .map(|(id, _)| *id)
            .collect();
        for device_id in gone {
            self.peer_lost(&device_id);
        }
    }

    fn mark_seen(&self, device_id: DeviceId) {
        self.lan_seen.lock().unwrap().insert(device_id, now_ms());
    }

    /// Sends what `device_id` may have missed while it wasn't reachable, then
    /// retries what failed to go out.
    async fn catch_up(self: &Arc<Self>, device_id: DeviceId) {
        if !self.send_catch_up(device_id).await {
            log::info!("catching up a LAN peer failed, retrying later");
        }
        self.resend_membership().await;
        let unsynced: Vec<_> = self.pending_sync.lock().unwrap().iter().copied().collect();
        for item_id in unsynced {
            self.sync_item(item_id).await;
        }
    }

    /// Sends `device_id`, over the LAN only, this device's transports, every
    /// membership op and the current epoch, which bring it back if it missed a
    /// rotation, then every item, removal and group name. That covers what
    /// was held for it, so a full catch-up releases those. Whether it acked
    /// all of it.
    pub(crate) async fn send_catch_up(&self, device_id: DeviceId) -> bool {
        let transports = self.own_transports().await;
        // What's held up to now is covered by these frames; what's held later
        // isn't. Noted with the engine locked, since a change is applied there
        // before its send is held.
        let (frames, covered) = {
            let engine = self.engine.lock().await;
            let covered = self.held.lock().unwrap().get(&device_id).map(|held| {
                let sends: HashSet<u64> = held.sends.iter().map(|send| send.seq).collect();
                (sends, held.dropped.clone())
            });
            let mut control = vec![LogEntry::Transports(transports)];
            control.extend(engine.membership_history().into_iter().map(LogEntry::Membership));
            if let Ok(response) = engine.catchup_response_for(device_id) {
                control.push(LogEntry::EpochCatchupResponse(response));
            }
            let control = control
                .iter()
                .filter_map(|entry| engine.seal_for_control(now_ms(), device_id, entry).ok())
                .map(direct::control_frame);
            // Retimes first, so no version wins on its own time before them.
            let items = engine
                .retime_ops()
                .chain(engine.active_items().map(|item| ItemOp::Add(item.clone())))
                .chain(engine.remove_ops())
                .chain(engine.group_name_ops())
                .filter_map(|op| {
                    let (_token, envelope) = engine.seal_for(device_id, &LogEntry::Item(op)).ok()?;
                    Some(direct::mailbox_frame(envelope))
                });
            (control.chain(items).collect::<Vec<_>>(), covered)
        };
        for chunk in chunks(&frames, CATCH_UP_CHUNK_BYTES) {
            if !self.deliver_direct(device_id, chunk).await {
                return false;
            }
        }
        if let Some((sends, dropped)) = covered {
            let released = self.unhold(
                device_id,
                |send| sends.contains(&send.seq),
                |item_id| dropped.contains(item_id),
            );
            self.released(released);
        }
        true
    }

    /// Removes the sends held for `device_id` that `send` picks, and the
    /// dropped items `dropped` picks. Returns the items they carried.
    fn unhold(
        &self,
        device_id: DeviceId,
        send: impl Fn(&HeldSend) -> bool,
        dropped: impl Fn(&ItemId) -> bool,
    ) -> HashSet<ItemId> {
        let mut all = self.held.lock().unwrap();
        let Some(held) = all.get_mut(&device_id) else {
            return HashSet::new();
        };
        let mut items = HashSet::new();
        held.sends.retain(|held_send| {
            let remove = send(held_send);
            if remove {
                items.extend(held_send.item);
            }
            !remove
        });
        held.dropped.retain(|item_id| {
            let remove = dropped(item_id);
            if remove {
                items.insert(*item_id);
            }
            !remove
        });
        if held.sends.is_empty() && held.dropped.is_empty() && !held.flushing {
            all.remove(&device_id);
        }
        items
    }

    /// Sends each envelope to its recipient, see `deliver_to`, and holds it
    /// for a recipient that can't get it now. Returns those. Errors if a
    /// recipient that reads the relay got nothing, with the first error.
    pub(crate) async fn deliver(&self, outbound: Outbound) -> Result<Vec<DeviceId>, SyncError> {
        self.deliver_item(outbound, None).await
    }

    /// `deliver` for the changes to `item`, which don't count as synced while held.
    pub(crate) async fn deliver_item(
        &self,
        outbound: Outbound,
        item: Option<ItemId>,
    ) -> Result<Vec<DeviceId>, SyncError> {
        // Each recipient's LAN frames, and the same envelopes for the relay.
        let mut by_recipient: HashMap<DeviceId, (Vec<Vec<u8>>, Outbound)> = HashMap::new();
        match outbound {
            Outbound::Mailbox(sealed) => {
                for (recipient, token, envelope) in sealed {
                    let (frames, relay) = by_recipient
                        .entry(recipient)
                        .or_insert_with(|| (Vec::new(), Outbound::Mailbox(Vec::new())));
                    frames.push(direct::mailbox_frame(envelope.clone()));
                    if let Outbound::Mailbox(relay) = relay {
                        relay.push((recipient, token, envelope));
                    }
                }
            }
            Outbound::Control(sealed) => {
                for (recipient, envelope) in sealed {
                    let (frames, relay) = by_recipient
                        .entry(recipient)
                        .or_insert_with(|| (Vec::new(), Outbound::Control(Vec::new())));
                    frames.push(direct::control_frame(envelope.clone()));
                    if let Outbound::Control(relay) = relay {
                        relay.push((recipient, envelope));
                    }
                }
            }
        }
        let mut first_error = None;
        let mut held = Vec::new();
        for (recipient, (frames, relay)) in by_recipient {
            match self.deliver_to(recipient, &frames, &relay, false).await {
                Ok(Delivery::Sent) => {}
                Ok(Delivery::Held { on_relay }) => {
                    self.hold(
                        recipient,
                        HeldSend {
                            seq: HELD_SENDS.fetch_add(1, Ordering::Relaxed),
                            frames,
                            relay,
                            on_relay,
                            item,
                        },
                    );
                    held.push(recipient);
                }
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        first_error.map_or(Ok(held), Err)
    }

    /// Sends to `recipient` over the LAN if it's nearby and acks, and through
    /// the relay if it polls it. Held if neither: the relay would be a dead
    /// end, and a rotation left there could strand it on an old epoch. A
    /// member that has a relay but doesn't poll still gets it there, for when
    /// it syncs by hand, once: `on_relay` says whether it has. Once it polls,
    /// it's sent there again, since the relay drops old messages.
    async fn deliver_to(
        &self,
        recipient: DeviceId,
        frames: &[Vec<u8>],
        relay: &Outbound,
        on_relay: bool,
    ) -> Result<Delivery, SyncError> {
        let held = Delivery::Held { on_relay };
        if self.deliver_direct(recipient, frames).await {
            return Ok(Delivery::Sent);
        }
        if !self.has_relay() {
            return Ok(held);
        }
        // A member that never said how it syncs, say on an older version, is
        // taken to poll, as every one did before.
        let relay_use = self.engine.lock().await.member_transports(&recipient).map(|t| t.relay);
        match relay_use {
            None | Some(RelayUse::Polling) => relay.clone().send(&self.relay()).await.map(|()| Delivery::Sent),
            Some(RelayUse::Configured) if !on_relay => match relay.clone().send(&self.relay()).await {
                Ok(()) => Ok(Delivery::Held { on_relay: true }),
                Err(e) => {
                    log::info!("leaving a change on the relay for a member failed: {e}");
                    Ok(held)
                }
            },
            Some(RelayUse::Configured | RelayUse::None) => Ok(held),
        }
    }

    fn hold(&self, recipient: DeviceId, send: HeldSend) {
        let mut held = self.held.lock().unwrap();
        let held = held.entry(recipient).or_default();
        held.sends.push_back(send);
        if held.sends.len() > MAX_HELD_SENDS
            && let Some(dropped) = held.sends.pop_front()
        {
            held.dropped.extend(dropped.item);
            log::warn!("too much held for a member, dropped the oldest");
        }
    }

    /// Tells the app about the items no member waits for any more.
    fn released(&self, items: HashSet<ItemId>) {
        let synced: Vec<ItemId> = items.into_iter().filter(|id| self.is_synced(id)).collect();
        if synced.is_empty() {
            return;
        }
        // Callers may hold the engine lock.
        let engine = Arc::clone(&self.engine);
        let events = self.events.clone();
        tokio::spawn(async move {
            let engine = engine.lock().await;
            for item_id in synced {
                if let Some(item) = engine.item(&item_id) {
                    events.send(SessionEvent::ItemUpsert(ItemSnapshot::new(&engine, item, true)));
                }
            }
        });
    }

    /// Drops the item sends held for `device_id` that it already has, e.g.
    /// from the copy left on the relay, which it read by syncing by hand. The
    /// caller holds the engine lock from the comparison until this returns, so
    /// an edit in between can't have a newer send dropped.
    pub(crate) fn confirm_held(&self, device_id: DeviceId, has: impl Fn(&ItemId) -> bool) {
        let released = self.unhold(device_id, |send| send.item.is_some_and(|item_id| has(&item_id)), &has);
        self.released(released);
    }

    /// Sends what was held for `device_id`, in order, as far as it now can.
    /// Works from a copy: the sends stay held until each went out, so a
    /// confirmation meanwhile still finds them.
    pub(crate) async fn flush_held(&self, device_id: DeviceId) {
        let pending: Vec<(u64, Vec<Vec<u8>>, Outbound, bool)> = {
            let mut all = self.held.lock().unwrap();
            let Some(held) = all.get_mut(&device_id) else {
                return;
            };
            if held.flushing {
                return;
            }
            held.flushing = true;
            held.sends
                .iter()
                .map(|send| (send.seq, send.frames.clone(), send.relay.clone(), send.on_relay))
                .collect()
        };
        // Each is still tried: one held since may now be left on the relay.
        let mut sent = HashSet::new();
        for (seq, frames, relay, on_relay) in pending {
            let delivered = self.deliver_to(device_id, &frames, &relay, on_relay).await;
            let mut all = self.held.lock().unwrap();
            let Some(held) = all.get_mut(&device_id) else {
                // The member left.
                return;
            };
            // Confirmed meanwhile.
            let Some(at) = held.sends.iter().position(|send| send.seq == seq) else {
                continue;
            };
            match delivered {
                Ok(Delivery::Sent) => sent.extend(held.sends.remove(at).and_then(|send| send.item)),
                Ok(Delivery::Held { on_relay }) => held.sends[at].on_relay = on_relay,
                Err(e) => log::info!("sending what was held for a member failed: {e}"),
            }
        }
        {
            let mut all = self.held.lock().unwrap();
            if let Some(held) = all.get_mut(&device_id) {
                held.flushing = false;
                // What was dropped for room waits for a catch-up, which sends every item.
                if held.sends.is_empty() && held.dropped.is_empty() {
                    all.remove(&device_id);
                }
            }
        }
        self.released(sent);
    }

    /// Drops what was held for a member that left, and the peer.
    pub(crate) fn forget_member(&self, device_id: DeviceId) {
        let held = self.held.lock().unwrap().remove(&device_id);
        if self.peers.lock().unwrap().remove(&device_id).is_some() {
            self.emit(SessionEvent::NearbyChanged);
        }
        if let Some(held) = held {
            self.released(held.items().collect());
        }
    }

    pub(crate) async fn flush_all_held(&self) {
        let held: Vec<DeviceId> = self.held.lock().unwrap().keys().copied().collect();
        for device_id in held {
            self.flush_held(device_id).await;
        }
    }

    /// Whether `recipient` is nearby and acked `frames`, at any of its
    /// addresses. A peer that doesn't is passed over for a while, see
    /// `FAILED_PEER_COOLDOWN_MS`.
    async fn deliver_direct(&self, recipient: DeviceId, frames: &[Vec<u8>]) -> bool {
        let (addrs, found) = match self.peers.lock().unwrap().get(&recipient) {
            Some(peer) if !peer.cooling_down() => (peer.addrs.clone(), peer.found),
            _ => return false,
        };
        let Some(key) = self.engine.lock().await.direct_ack_key(&recipient, false) else {
            return false;
        };
        let mut reached = None;
        for addr in addrs {
            match direct::deliver(addr, &key, frames, DELIVER_TIMEOUT).await {
                Ok(()) => {
                    reached = Some(addr);
                    break;
                }
                Err(e) => log::info!("LAN delivery to {addr} failed: {e}"),
            }
        }
        let changed = match self.peers.lock().unwrap().get_mut(&recipient) {
            Some(peer) if peer.found == found => {
                let was_cooling_down = peer.cooling_down();
                peer.failed_at_ms = reached.is_none().then(now_ms);
                if let Some(i) = reached.and_then(|addr| peer.addrs.iter().position(|a| *a == addr)) {
                    peer.addrs[..=i].rotate_right(1);
                }
                was_cooling_down != peer.cooling_down()
            }
            _ => false,
        };
        if changed {
            self.emit(SessionEvent::NearbyChanged);
        }
        if reached.is_some() {
            self.mark_seen(recipient);
        }
        reached.is_some()
    }

    /// Catches up the peers passed over for now. After a new epoch: a peer
    /// on the old one couldn't ack the last catch-up, and may now.
    pub(crate) async fn retry_passed_over_peers(&self) {
        let failed: Vec<DeviceId> = self
            .peers
            .lock()
            .unwrap()
            .iter_mut()
            .filter(|(_, peer)| peer.failed_at_ms.is_some())
            .map(|(id, peer)| {
                peer.retry_now();
                *id
            })
            .collect();
        for device_id in failed {
            self.send_catch_up(device_id).await;
        }
    }

    /// Catches up the peers whose cooldown ran out, which also tries them again.
    fn retry_failed_peers(self: &Arc<Self>) {
        let due: Vec<DeviceId> = self
            .peers
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, peer)| peer.failed_at_ms.is_some() && !peer.cooling_down())
            .map(|(id, _)| *id)
            .collect();
        for device_id in due {
            let session = Arc::clone(self);
            tokio::spawn(async move { session.catch_up(device_id).await });
        }
    }

    /// Asks each nearby peer for the encrypted blob and stores it. The store
    /// is content-addressed, so only bytes that land under `blob_id` count.
    pub(crate) async fn fetch_blob_nearby(&self, blob_id: &BlobId) -> bool {
        // Every address: the first may be on an interface that doesn't reach.
        let peers: Vec<SocketAddr> = self
            .peers
            .lock()
            .unwrap()
            .values()
            .filter(|peer| !peer.cooling_down())
            .flat_map(|peer| peer.addrs.iter().copied())
            .collect();
        let Ok(store) = self.engine.lock().await.blob_store() else {
            return false;
        };
        for addr in peers {
            // Dropped unfinished, it leaves nothing behind.
            let mut writer = match store.writer() {
                Ok(writer) => writer,
                Err(e) => {
                    log::warn!("can't store a fetched blob: {e}");
                    return false;
                }
            };
            match direct::fetch_blob(addr, blob_id, BLOB_IDLE_TIMEOUT, |chunk| writer.write_all(chunk)).await {
                // Checked before it's stored, so wrong bytes never touch the store.
                Ok(true) => match writer.finish_as(blob_id) {
                    Ok(true) => return true,
                    Ok(false) => log::info!("a LAN peer sent the wrong blob"),
                    Err(e) => log::warn!("can't store a fetched blob: {e}"),
                },
                Ok(false) => {}
                Err(e) => log::info!("fetching a blob from a LAN peer failed: {e}"),
            }
        }
        false
    }
}

/// Serves every connecting peer until the service stops.
async fn accept_loop(session: Weak<Session>, listener: DirectListener) {
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_SERVED_CONNECTIONS));
    loop {
        let mut conn = match listener.accept().await {
            Ok((conn, _)) => conn,
            Err(e) => {
                log::warn!("LAN listener stopped: {e}");
                return;
            }
        };
        let Some(strong) = session.upgrade() else { return };
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            log::info!("dropped a LAN connection: {MAX_SERVED_CONNECTIONS} already being served");
            continue;
        };
        tokio::spawn(async move {
            let _slot = slot;
            let served = direct::serve(&mut conn, &strong.engine, now_ms(), SERVE_TIMEOUT).await;
            match served {
                Ok(served) => {
                    for sender in &served.senders {
                        strong.mark_seen(*sender);
                    }
                    if served.summary.applied > 0 {
                        strong.report_inbound().await;
                    }
                    // A blob request brings nothing to report.
                    if served.summary != SyncSummary::default() {
                        strong.emit(SessionEvent::SyncCompleted {
                            path: SyncPath::Direct,
                            summary: served.summary,
                        });
                    }
                }
                Err(e) => log::info!("serving a LAN peer failed: {e}"),
            }
        });
    }
}

/// Keeps this device's advert current and turns other adverts into peers.
async fn presence_loop(session: Weak<Session>, mut presence: LanPresence) {
    let browser = match presence.browse() {
        Ok(browser) => browser,
        Err(e) => return log::warn!("LAN discovery unavailable: {e}"),
    };
    let Some(recheck) = session.upgrade().map(|s| Arc::clone(&s.presence_recheck)) else {
        return;
    };
    let mut refresh = tokio::time::interval(ADVERTISE_EVERY);
    let mut advertised = None;
    // Adverts no member matched yet, by name. mDNS doesn't report them again,
    // so they're matched once this device joins or learns of a new member.
    let mut unmatched: HashMap<String, (Vec<SocketAddr>, Vec<u8>)> = HashMap::new();
    loop {
        tokio::select! {
            _ = refresh.tick() => {
                let Some(session) = session.upgrade() else { return };
                session.retry_failed_peers();
                session.refresh_advert(&mut presence, &mut advertised).await;
                session.match_unmatched(&mut unmatched).await;
            }
            _ = recheck.notified() => {
                let Some(session) = session.upgrade() else { return };
                session.refresh_advert(&mut presence, &mut advertised).await;
                session.match_unmatched(&mut unmatched).await;
            }
            seen = browser.next() => {
                let Some(seen) = seen else { return };
                let Some(session) = session.upgrade() else { return };
                match seen {
                    Presence::Seen { name, addrs, value } => {
                        let Some(token) = hex::decode(&value) else { continue };
                        // A stale entry would later match with old addresses.
                        if session.advert_seen(&name, &addrs, &token).await {
                            unmatched.remove(&name);
                        } else {
                            unmatched.insert(name, (addrs, token));
                        }
                    }
                    Presence::Gone { name } => {
                        unmatched.remove(&name);
                        session.advert_gone(&name);
                    }
                }
            }
        }
    }
}

impl Session {
    /// Advertises this hour's token for the current epoch, or nothing without one.
    async fn refresh_advert(&self, presence: &mut LanPresence, advertised: &mut Option<[u8; 32]>) {
        let token = self.own_presence_token().await;
        if token == *advertised {
            return;
        }
        let result = match &token {
            Some(token) => presence.advertise(token),
            None => {
                presence.withdraw();
                Ok(())
            }
        };
        match result {
            Ok(()) => *advertised = token,
            Err(e) => log::warn!("LAN advert failed: {e}"),
        }
    }

    /// Makes a peer of the member that advertised `token`. False if none did.
    async fn advert_seen(self: &Arc<Self>, name: &str, addrs: &[SocketAddr], token: &[u8]) -> bool {
        let Some(device_id) = self.member_for_token(token).await else {
            return false;
        };
        self.peer_found(device_id, addrs.to_vec(), Some(name.to_owned()));
        true
    }

    async fn match_unmatched(self: &Arc<Self>, unmatched: &mut HashMap<String, (Vec<SocketAddr>, Vec<u8>)>) {
        let mut matched = Vec::new();
        for (name, (addrs, token)) in unmatched.iter() {
            if self.advert_seen(name, addrs, token).await {
                matched.push(name.clone());
            }
        }
        for name in matched {
            unmatched.remove(&name);
        }
    }

    /// Wakes the presence loop, so adverts are matched against the new members
    /// and epoch, and this device's own advert follows.
    pub(crate) fn membership_changed(&self) {
        self.presence_recheck.notify_one();
    }
}

impl Session {
    /// `None` while this device has no epoch: it isn't in a group to find.
    pub(crate) async fn own_presence_token(&self) -> Option<[u8; 32]> {
        let engine = self.engine.lock().await;
        let epoch = engine.current_epoch()?;
        Some(epoch.presence_token(&engine.device_id(), current_hour()))
    }

    /// The other member that `token` belongs to, this hour or one either side:
    /// clocks differ, and a peer may still advertise the last hour's token.
    /// The previous epoch counts too: a member that missed the last rotation
    /// still advertises under it, and its catch-up brings it the new one.
    pub(crate) async fn member_for_token(&self, token: &[u8]) -> Option<DeviceId> {
        let engine = self.engine.lock().await;
        let epochs: Vec<_> = [engine.current_epoch()?]
            .into_iter()
            .chain(engine.previous_epoch())
            .collect();
        let me = engine.device_id();
        let hour = current_hour();
        engine
            .active_members()
            .map(|member| member.device_id)
            .filter(|id| *id != me)
            .find(|id| {
                epochs.iter().any(|epoch| {
                    [hour.saturating_sub(1), hour, hour + 1]
                        .iter()
                        .any(|h| epoch.presence_token(id, *h) == token)
                })
            })
    }
}

fn current_hour() -> u64 {
    now_ms() / 3_600_000
}

/// Splits `frames` into runs of about `max_bytes`, each at least one frame.
/// Always at least one run: even an empty catch-up is sent, since the signed
/// ack shows the peer is there.
pub(crate) fn chunks(frames: &[Vec<u8>], max_bytes: usize) -> Vec<&[Vec<u8>]> {
    let mut chunks = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, frame) in frames.iter().enumerate() {
        if i > start && size + frame.len() > max_bytes {
            chunks.push(&frames[start..i]);
            (start, size) = (i, 0);
        }
        size += frame.len();
    }
    chunks.push(&frames[start..]);
    chunks
}
