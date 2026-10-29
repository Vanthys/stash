//! LAN sync (technical.md section 6): the listener, mDNS presence, the peers
//! found with it, and `deliver`, which sends each envelope over the LAN when
//! its recipient is nearby and signs for it, and through the relay otherwise.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Weak};
use std::time::Duration;

use stash_engine::direct;
use stash_engine::sync::{SyncError, SyncSummary};
use stash_schema::{BlobId, DeviceId, ItemOp, LogEntry, hex};
use stash_transport::{DirectListener, LanPresence, Presence};
use tokio::task::JoinHandle;

use super::{Outbound, Session, SessionError, SessionEvent, SyncPath, now_ms};

/// How long a nearby peer gets to sign for a delivery before the relay is used.
const DELIVER_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a connecting peer may take to send everything and close.
const SERVE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a blob transfer may stall before trying the next source.
const BLOB_IDLE_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the advert is refreshed: tokens change every hour and epoch.
/// Peers whose cooldown ran out are retried as often.
const ADVERTISE_EVERY: Duration = Duration::from_secs(60);
/// How long a peer that didn't sign for a delivery is passed over. It stays
/// known: mDNS may not report it again for a long time.
const FAILED_PEER_COOLDOWN_MS: u64 = 30_000;

/// A member reachable on the LAN right now.
#[derive(Debug, Clone)]
pub(crate) struct Peer {
    addr: SocketAddr,
    /// The mDNS advert it was found by, to drop it when that goes away.
    advert: Option<String>,
    /// When a delivery to it last failed, if it hasn't succeeded since.
    failed_at_ms: Option<u64>,
}

impl Peer {
    fn cooling_down(&self) -> bool {
        self.failed_at_ms
            .is_some_and(|failed| now_ms().saturating_sub(failed) < FAILED_PEER_COOLDOWN_MS)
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
    /// Starts listening for LAN peers and finding them over mDNS. Restarts a
    /// running service.
    pub async fn start_lan(self: &Arc<Self>) -> Result<(), SessionError> {
        self.start_lan_with(true).await
    }

    pub async fn stop_lan(&self) {
        *self.lan.lock().await = None;
        self.peers.lock().unwrap().clear();
        self.emit(SessionEvent::NearbyChanged);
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

    /// Records a member reachable at `addr`. A member that wasn't nearby
    /// before, or that a delivery failed to, is caught up on what it may have
    /// missed.
    pub(crate) fn peer_found(self: &Arc<Self>, device_id: DeviceId, addr: SocketAddr, advert: Option<String>) {
        let peer = Peer {
            addr,
            advert,
            failed_at_ms: None,
        };
        // A failed peer is caught up once its cooldown runs out, so finding it
        // again, which clears the failure, takes that over.
        let appeared = match self.peers.lock().unwrap().insert(device_id, peer) {
            None => true,
            Some(old) => old.failed_at_ms.is_some(),
        };
        self.mark_seen(device_id);
        if appeared {
            log::info!("LAN peer found at {addr}");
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

    /// Sends what `device_id` may have missed while it wasn't reachable:
    /// membership messages that didn't go out, every item, removal and group
    /// name, and the items that failed to sync. The full set goes over the LAN
    /// only: whatever the device missed is already in its relay mailbox.
    async fn catch_up(self: &Arc<Self>, device_id: DeviceId) {
        self.resend_membership().await;
        let frames = {
            let engine = self.engine.lock().await;
            let ops = engine
                .active_items()
                .map(|item| ItemOp::Add(item.clone()))
                .chain(engine.remove_ops())
                .chain(engine.group_name_ops())
                .collect::<Vec<_>>();
            ops.into_iter()
                .filter_map(|op| {
                    let (_token, envelope) = engine.seal_for(device_id, &LogEntry::Item(op)).ok()?;
                    Some(direct::mailbox_frame(envelope))
                })
                .collect::<Vec<_>>()
        };
        // Sent even when empty: the signed ack still shows the peer is there.
        if !self.deliver_direct(device_id, &frames).await {
            log::info!("catching up a LAN peer failed, retrying later");
        }
        let unsynced: Vec<_> = self.pending_sync.lock().unwrap().iter().copied().collect();
        for item_id in unsynced {
            self.sync_item(item_id).await;
        }
    }

    /// Sends each envelope to its recipient over the LAN if it's nearby and
    /// signs for it, and through the relay otherwise. Errors if a recipient
    /// got nothing, with the first error.
    pub(crate) async fn deliver(&self, outbound: Outbound) -> Result<(), SyncError> {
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
        for (recipient, (frames, relay)) in by_recipient {
            if self.deliver_direct(recipient, &frames).await {
                continue;
            }
            if let Err(e) = relay.send(&self.relay()).await {
                first_error.get_or_insert(e);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Whether `recipient` is nearby and signed for `frames`. A peer that
    /// doesn't is passed over for a while, see `FAILED_PEER_COOLDOWN_MS`.
    async fn deliver_direct(&self, recipient: DeviceId, frames: &[Vec<u8>]) -> bool {
        let addr = match self.peers.lock().unwrap().get(&recipient) {
            Some(peer) if !peer.cooling_down() => peer.addr,
            _ => return false,
        };
        let Some(key) = self.engine.lock().await.member_key(&recipient) else {
            return false;
        };
        let delivered = direct::deliver(addr, &key, frames, DELIVER_TIMEOUT).await;
        if let Err(e) = &delivered {
            log::info!("LAN delivery failed, using the relay: {e}");
        }
        let failed_at_ms = delivered.is_err().then(now_ms);
        let changed = match self.peers.lock().unwrap().get_mut(&recipient) {
            Some(peer) => {
                let was_cooling_down = peer.cooling_down();
                peer.failed_at_ms = failed_at_ms;
                was_cooling_down != peer.cooling_down()
            }
            None => false,
        };
        if changed {
            self.emit(SessionEvent::NearbyChanged);
        }
        if delivered.is_ok() {
            self.mark_seen(recipient);
        }
        delivered.is_ok()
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
        let peers: Vec<SocketAddr> = self
            .peers
            .lock()
            .unwrap()
            .values()
            .filter(|peer| !peer.cooling_down())
            .map(|peer| peer.addr)
            .collect();
        for addr in peers {
            match direct::fetch_blob(addr, blob_id, BLOB_IDLE_TIMEOUT).await {
                Ok(Some(ciphertext)) => {
                    let stored = self.engine.lock().await.store_attachment_ciphertext(&ciphertext);
                    if stored.is_ok_and(|id| id == *blob_id) {
                        return true;
                    }
                }
                Ok(None) => {}
                Err(e) => log::info!("fetching a blob from a LAN peer failed: {e}"),
            }
        }
        false
    }
}

/// Serves every connecting peer until the service stops.
async fn accept_loop(session: Weak<Session>, listener: DirectListener) {
    loop {
        let mut conn = match listener.accept().await {
            Ok((conn, _)) => conn,
            Err(e) => {
                log::warn!("LAN listener stopped: {e}");
                return;
            }
        };
        let Some(strong) = session.upgrade() else { return };
        tokio::spawn(async move {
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
        // IPv4 first: it needs no interface scope.
        if let Some(addr) = addrs.iter().find(|a| a.is_ipv4()).or(addrs.first()).copied() {
            self.peer_found(device_id, addr, Some(name.to_owned()));
        }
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
    async fn own_presence_token(&self) -> Option<[u8; 32]> {
        let engine = self.engine.lock().await;
        let epoch = engine.current_epoch()?;
        Some(epoch.presence_token(&engine.device_id(), current_hour()))
    }

    /// The other member that `token` belongs to, this hour or one either side:
    /// clocks differ, and a peer may still advertise the last hour's token.
    async fn member_for_token(&self, token: &[u8]) -> Option<DeviceId> {
        let engine = self.engine.lock().await;
        let epoch = engine.current_epoch()?;
        let me = engine.device_id();
        let hour = current_hour();
        engine
            .active_members()
            .map(|member| member.device_id)
            .filter(|id| *id != me)
            .find(|id| {
                [hour.saturating_sub(1), hour, hour + 1]
                    .iter()
                    .any(|h| epoch.presence_token(id, *h) == token)
            })
    }
}

fn current_hour() -> u64 {
    now_ms() / 3_600_000
}
