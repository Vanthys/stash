//! Nearby pairing (technical.md section 6). A device waiting to join
//! advertises itself over mDNS, a member picks it from a list, and the two
//! pair over one direct connection once both users saw the same 6-digit code.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Weak};
use std::time::Duration;

use stash_crdt::{pair_commitment, short_code, verified_join};
use stash_schema::version::{self, Received};
use stash_schema::{DevicePublicIdentity, PairFrame, PairRelay, wire};
use stash_transport::{DirectConnection, DirectListener, FrameWriter, LanPresence, Presence};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::{Relay, Session, SessionError, SessionEvent};

/// How long each side waits for the other's next step.
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the users get to compare the codes.
const CONFIRM_TIMEOUT: Duration = if cfg!(test) {
    Duration::from_secs(2)
} else {
    Duration::from_secs(120)
};

/// A device waiting to join, as the inviter's list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairable {
    /// Its mDNS advert, which is random per run.
    pub id: String,
    /// The name it suggests. Unverified: anyone can advertise any name.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NearbyEvent {
    /// The inviter's list of devices waiting to join changed.
    PairablesChanged,
    /// Both sides show `code` and wait for their user. `peer_name` is the
    /// name the joining device suggests, on the inviter.
    Code {
        code: u32,
        peer_name: Option<String>,
    },
    /// This side's user confirmed; the other's hasn't yet.
    WaitingForPeer,
    /// The joining device is in the group and on `relay`, if the inviter had one.
    Joined {
        relay: Option<Relay>,
    },
    /// The inviter admitted the device.
    Admitted(stash_schema::DeviceId),
    Failed(PairFailure),
}

/// Why a nearby pairing ended without one. Cancelling on this side reports nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairFailure {
    /// The other side cancelled, or went away.
    Cancelled,
    TimedOut,
    /// The joining device is already pairing with someone else.
    Busy,
    /// Something that shouldn't happen, e.g. a response the other side didn't commit to.
    Error(String),
}

/// How an exchange stopped short.
enum Stop {
    /// This side's user cancelled.
    Here,
    Failed(PairFailure),
}

impl From<PairFailure> for Stop {
    fn from(failure: PairFailure) -> Self {
        Stop::Failed(failure)
    }
}

fn error(e: impl std::fmt::Display) -> Stop {
    Stop::Failed(PairFailure::Error(e.to_string()))
}

/// Background tasks that stop when dropped.
struct Tasks(Vec<JoinHandle<()>>);

impl Drop for Tasks {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

struct Found {
    name: String,
    addrs: Vec<SocketAddr>,
}

/// The one pairing in progress.
struct Active {
    id: u64,
    /// Takes the user's answer to the code.
    answer: Option<oneshot::Sender<bool>>,
    /// Admitting or joining, which runs to the end: stopping halfway could
    /// admit a device that never gets its response.
    settled: bool,
    _task: Tasks,
}

#[derive(Default)]
pub(crate) struct Nearby {
    /// The joining side's listener and advert.
    listening: Option<Tasks>,
    /// The inviting side's browse.
    browsing: Option<Tasks>,
    found: HashMap<String, Found>,
    active: Option<Active>,
    next_id: u64,
}

impl Nearby {
    /// Stops the pairing in progress, unless it's settled. The other side
    /// sees the connection close.
    fn cancel_unsettled(&mut self) {
        if self.active.as_ref().is_some_and(|a| !a.settled) {
            self.active = None;
        }
    }
}

impl Session {
    /// Makes this device, which is waiting to join, show up on members'
    /// invite screens as `name`. Restarts if running.
    pub async fn nearby_listen(self: &Arc<Self>, name: String) -> Result<(), SessionError> {
        self.nearby_listen_with(Some(name)).await.map(|_| ())
    }

    /// `name` `None` skips mDNS, for tests that connect by address.
    pub(crate) async fn nearby_listen_with(self: &Arc<Self>, name: Option<String>) -> Result<SocketAddr, SessionError> {
        self.nearby.lock().unwrap().listening = None;
        let listener = DirectListener::bind("0.0.0.0:0").await?;
        let addr = listener.local_addr()?;
        let mut tasks = vec![tokio::spawn(listen_loop(Arc::downgrade(self), listener))];
        if let Some(name) = name {
            match LanPresence::start_pairing(addr.port()).and_then(|mut presence| {
                presence.advertise_name(&name)?;
                Ok(presence)
            }) {
                // Kept alive by the task until it's aborted.
                Ok(presence) => tasks.push(tokio::spawn(async move {
                    let _presence = presence;
                    std::future::pending::<()>().await
                })),
                Err(e) => log::warn!("can't advertise for nearby pairing: {e}"),
            }
        }
        self.nearby.lock().unwrap().listening = Some(Tasks(tasks));
        Ok(addr)
    }

    /// Stops advertising, and cancels a pairing in progress.
    pub fn nearby_listen_stop(&self) {
        let mut nearby = self.nearby.lock().unwrap();
        nearby.listening = None;
        nearby.cancel_unsettled();
    }

    /// Starts looking for devices waiting to join. Restarts if running.
    pub fn nearby_browse(self: &Arc<Self>) -> Result<(), SessionError> {
        let presence = LanPresence::start_pairing(0).map_err(|e| SessionError::Nearby(e.to_string()))?;
        let mut nearby = self.nearby.lock().unwrap();
        nearby.found.clear();
        nearby.browsing = Some(Tasks(vec![tokio::spawn(browse_loop(Arc::downgrade(self), presence))]));
        Ok(())
    }

    /// Stops looking, and cancels a pairing in progress.
    pub fn nearby_browse_stop(&self) {
        let mut nearby = self.nearby.lock().unwrap();
        nearby.browsing = None;
        nearby.found.clear();
        nearby.cancel_unsettled();
    }

    /// The devices waiting to join that the browse found, by name.
    pub fn nearby_pairables(&self) -> Vec<Pairable> {
        let mut pairables: Vec<Pairable> = self
            .nearby
            .lock()
            .unwrap()
            .found
            .iter()
            .map(|(id, found)| Pairable {
                id: id.clone(),
                name: found.name.clone(),
            })
            .collect();
        pairables.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        pairables
    }

    /// Starts pairing with a device from `nearby_pairables`. How it goes
    /// arrives as `NearbyEvent`s.
    pub fn nearby_pair(self: &Arc<Self>, id: &str) -> Result<(), SessionError> {
        let (name, addrs) = match self.nearby.lock().unwrap().found.get(id) {
            Some(found) => (found.name.clone(), found.addrs.clone()),
            None => return Err(SessionError::Nearby("that device is no longer nearby".to_string())),
        };
        self.nearby_pair_at(addrs, name)
    }

    pub(crate) fn nearby_pair_at(self: &Arc<Self>, addrs: Vec<SocketAddr>, name: String) -> Result<(), SessionError> {
        let session = Arc::clone(self);
        self.start_active(move |id, answer| async move {
            let result = session.invite(id, &addrs, &name, answer).await;
            session.end_active(id, result);
        })
        .ok_or_else(|| SessionError::Nearby("already pairing with a device".to_string()))
    }

    /// The user saw the same code on both devices.
    pub fn nearby_confirm(&self) {
        if let Some(answer) = self
            .nearby
            .lock()
            .unwrap()
            .active
            .as_mut()
            .and_then(|a| a.answer.take())
        {
            let _ = answer.send(true);
        }
    }

    /// Cancels the pairing in progress, which then reports nothing more.
    /// Before it's confirmed on both sides, nothing is admitted; after, the
    /// admission runs to the end.
    pub fn nearby_cancel(&self) {
        self.nearby.lock().unwrap().cancel_unsettled();
    }

    /// Marks the pairing `id` settled. False if it was cancelled meanwhile.
    fn settle(&self, id: u64) -> bool {
        match self.nearby.lock().unwrap().active.as_mut() {
            Some(active) if active.id == id => {
                active.settled = true;
                true
            }
            _ => false,
        }
    }

    /// Runs `exchange` as the one pairing in progress. `None` if there is one.
    fn start_active<F, Fut>(&self, exchange: F) -> Option<()>
    where
        F: FnOnce(u64, oneshot::Receiver<bool>) -> Fut,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut nearby = self.nearby.lock().unwrap();
        if nearby.active.is_some() {
            return None;
        }
        nearby.next_id += 1;
        let id = nearby.next_id;
        let (answer, answered) = oneshot::channel();
        let task = tokio::spawn(exchange(id, answered));
        nearby.active = Some(Active {
            id,
            answer: Some(answer),
            settled: false,
            _task: Tasks(vec![task]),
        });
        Some(())
    }

    fn end_active(&self, id: u64, result: Result<NearbyEvent, Stop>) {
        {
            let mut nearby = self.nearby.lock().unwrap();
            if nearby.active.as_ref().is_some_and(|a| a.id == id) {
                // Not dropped here: that would abort the task running this.
                if let Some(active) = nearby.active.take() {
                    std::mem::forget(active._task);
                }
            }
        }
        match result {
            Ok(event) => self.emit(SessionEvent::Nearby(event)),
            Err(Stop::Failed(failure)) => self.emit(SessionEvent::Nearby(NearbyEvent::Failed(failure))),
            Err(Stop::Here) => {}
        }
    }

    /// The inviting side.
    async fn invite(
        self: &Arc<Self>,
        id: u64,
        addrs: &[SocketAddr],
        name: &str,
        answer: oneshot::Receiver<bool>,
    ) -> Result<NearbyEvent, Stop> {
        let mut link = Link::connect(addrs).await?;
        let own_join = self.engine.lock().await.own_join_op();
        let own = verified_join(&own_join).map_err(error)?.clone();
        let nonce = stash_crypto::random_secret();
        link.send(&PairFrame::Commit(pair_commitment(&own, &nonce))).await?;

        let PairFrame::Hello {
            join: joiner_join,
            nonce: joiner_nonce,
        } = link.next(STEP_TIMEOUT).await?
        else {
            return Err(error("the other device answered out of order"));
        };
        let joiner = verified_join(&joiner_join).map_err(error)?.clone();
        link.send(&PairFrame::Reveal { join: own_join, nonce }).await?;
        self.emit(SessionEvent::Nearby(NearbyEvent::Code {
            code: short_code(&own, &joiner, &nonce, &joiner_nonce),
            peer_name: Some(name.to_string()),
        }));

        link.both_confirm(answer, || self.emit(SessionEvent::Nearby(NearbyEvent::WaitingForPeer)))
            .await?;
        if !self.settle(id) {
            return Err(Stop::Here);
        }

        let response = self.admit(&joiner_join).await.map_err(error)?;
        self.resync_for_new_member();
        let relay = self.connection.read().unwrap().relay.clone();
        let relay = match relay {
            Some(relay) => {
                let plaintext = wire::encode(&PairRelay {
                    url: relay.url,
                    passphrase: relay.passphrase,
                })
                .map_err(error)?;
                Some(
                    self.engine
                        .lock()
                        .await
                        .seal_for_device(&joiner, &plaintext)
                        .map_err(error)?,
                )
            }
            None => None,
        };
        link.send(&PairFrame::Accept { response, relay }).await?;
        // It's admitted either way; this only says whether it applied.
        if !matches!(link.next(STEP_TIMEOUT).await, Ok(PairFrame::Done)) {
            log::info!("a device paired nearby didn't confirm it joined");
        }
        Ok(NearbyEvent::Admitted(joiner.device_id))
    }

    /// The joining side, for a connection the listener accepted.
    async fn join_nearby(
        self: &Arc<Self>,
        id: u64,
        conn: DirectConnection,
        answer: oneshot::Receiver<bool>,
    ) -> Result<NearbyEvent, Stop> {
        let mut link = Link::new(conn);
        let PairFrame::Commit(commitment) = link.next(STEP_TIMEOUT).await? else {
            return Err(error("the other device started out of order"));
        };
        let own_join = self.engine.lock().await.own_join_op();
        let own = verified_join(&own_join).map_err(error)?.clone();
        let nonce = stash_crypto::random_secret();
        link.send(&PairFrame::Hello { join: own_join, nonce }).await?;

        let PairFrame::Reveal {
            join: inviter_join,
            nonce: inviter_nonce,
        } = link.next(STEP_TIMEOUT).await?
        else {
            return Err(error("the other device answered out of order"));
        };
        let inviter = verified_join(&inviter_join).map_err(error)?.clone();
        if pair_commitment(&inviter, &inviter_nonce) != commitment {
            link.cancel().await;
            return Err(error("the other device changed what it sent"));
        }
        self.emit(SessionEvent::Nearby(NearbyEvent::Code {
            code: short_code(&inviter, &own, &inviter_nonce, &nonce),
            peer_name: None,
        }));

        link.confirm(answer).await?;
        self.emit(SessionEvent::Nearby(NearbyEvent::WaitingForPeer));

        let PairFrame::Accept { response, relay } = link.next(CONFIRM_TIMEOUT).await? else {
            return Err(error("the other device answered out of order"));
        };
        // Only the device whose code the user confirmed may admit this one.
        if response.sender_join != inviter_join {
            link.cancel().await;
            return Err(error("the response came from a different device"));
        }
        let relay = match relay {
            Some(sealed) => Some(self.open_pair_relay(&inviter, &sealed).await.map_err(error)?),
            None => None,
        };
        if !self.settle(id) {
            return Err(Stop::Here);
        }
        if let Err(e) = self.engine.lock().await.apply_pair_response(&response) {
            link.cancel().await;
            return Err(error(e));
        }
        self.finish_join(relay.clone()).await.map_err(error)?;
        let _ = link.send(&PairFrame::Done).await;
        Ok(NearbyEvent::Joined { relay })
    }

    async fn open_pair_relay(
        &self,
        inviter: &DevicePublicIdentity,
        sealed: &stash_schema::SealedBytes,
    ) -> Result<Relay, SessionError> {
        let plaintext = self.engine.lock().await.open_from_device(inviter, sealed)?;
        let relay: PairRelay = wire::decode(&plaintext).map_err(|e| SessionError::Nearby(e.to_string()))?;
        Ok(Relay {
            url: relay.url,
            passphrase: relay.passphrase,
        })
    }
}

/// Hands each inviter's connection to `join_nearby`, one at a time.
async fn listen_loop(session: Weak<Session>, listener: DirectListener) {
    loop {
        let conn = match listener.accept().await {
            Ok((conn, _)) => conn,
            Err(e) => {
                log::info!("nearby pairing accept failed: {e}");
                continue;
            }
        };
        let Some(strong) = session.upgrade() else { return };
        let joining = Arc::clone(&strong);
        let mut conn = Some(conn);
        let started = strong.start_active(|id, answer| {
            let conn = conn.take().expect("started once");
            async move {
                let result = joining.join_nearby(id, conn, answer).await;
                joining.end_active(id, result);
            }
        });
        if started.is_none()
            && let Some(mut conn) = conn
        {
            tokio::spawn(async move {
                let _ = conn.send_frame(&version::encode(&PairFrame::Busy)).await;
                let _ = conn.finish().await;
                // Closing with its frames unread would reset the connection
                // and lose the `Busy`, so wait for it to close first.
                let _ = tokio::time::timeout(STEP_TIMEOUT, async {
                    while let Ok(Some(_)) = conn.recv_frame().await {}
                })
                .await;
            });
        }
    }
}

/// Keeps the list of devices waiting to join.
async fn browse_loop(session: Weak<Session>, presence: LanPresence) {
    let browser = match presence.browse() {
        Ok(browser) => browser,
        Err(e) => return log::warn!("can't look for nearby devices: {e}"),
    };
    while let Some(seen) = browser.next().await {
        let Some(session) = session.upgrade() else { return };
        {
            let mut nearby = session.nearby.lock().unwrap();
            match seen {
                Presence::Seen { name, mut addrs, value } => {
                    // IPv4 first: it needs no interface scope.
                    addrs.sort_by_key(|addr| !addr.is_ipv4());
                    nearby.found.insert(name, Found { name: value, addrs });
                }
                Presence::Gone { name } => {
                    nearby.found.remove(&name);
                }
            }
        }
        session.emit(SessionEvent::Nearby(NearbyEvent::PairablesChanged));
    }
}

/// One side of the exchange. A task reads the other side's frames, so waiting
/// on the user can watch for the other side giving up at the same time.
struct Link {
    incoming: mpsc::UnboundedReceiver<Result<PairFrame, PairFailure>>,
    writer: FrameWriter,
    _reader: Tasks,
}

impl Link {
    async fn connect(addrs: &[SocketAddr]) -> Result<Self, Stop> {
        for addr in addrs {
            match tokio::time::timeout(STEP_TIMEOUT, DirectConnection::connect(addr)).await {
                Ok(Ok(conn)) => return Ok(Self::new(conn)),
                Ok(Err(e)) => log::info!("can't reach a nearby device at {addr}: {e}"),
                Err(_) => log::info!("can't reach a nearby device at {addr}: timed out"),
            }
        }
        Err(error("can't reach that device"))
    }

    fn new(conn: DirectConnection) -> Self {
        let (mut reader, writer) = conn.split();
        let (sender, incoming) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            loop {
                let frame = match reader.recv_frame().await {
                    Ok(Some(bytes)) => match version::decode::<PairFrame>(&bytes) {
                        Received::Message(PairFrame::Cancel) => Err(PairFailure::Cancelled),
                        Received::Message(PairFrame::Busy) => Err(PairFailure::Busy),
                        Received::Message(frame) => Ok(frame),
                        Received::Incompatible(e) => Err(PairFailure::Error(e.to_string())),
                        Received::Malformed => Err(PairFailure::Error("not a pairing message".to_string())),
                    },
                    Ok(None) | Err(_) => Err(PairFailure::Cancelled),
                };
                let last = frame.is_err();
                if sender.send(frame).is_err() || last {
                    return;
                }
            }
        });
        Self {
            incoming,
            writer,
            _reader: Tasks(vec![task]),
        }
    }

    async fn send(&mut self, frame: &PairFrame) -> Result<(), Stop> {
        self.writer
            .send_frame(&version::encode(frame))
            .await
            .map_err(|_| Stop::Failed(PairFailure::Cancelled))
    }

    async fn cancel(&mut self) {
        let _ = self.send(&PairFrame::Cancel).await;
    }

    async fn next(&mut self, timeout: Duration) -> Result<PairFrame, Stop> {
        match tokio::time::timeout(timeout, self.incoming.recv()).await {
            Ok(Some(frame)) => Ok(frame?),
            Ok(None) => Err(Stop::Failed(PairFailure::Cancelled)),
            Err(_) => {
                self.cancel().await;
                Err(Stop::Failed(PairFailure::TimedOut))
            }
        }
    }

    /// The joining side: waits for its user, then says so. The inviter sends
    /// nothing meanwhile but a cancel.
    async fn confirm(&mut self, answer: oneshot::Receiver<bool>) -> Result<(), Stop> {
        tokio::select! {
            answered = tokio::time::timeout(CONFIRM_TIMEOUT, answer) => match answered {
                Ok(Ok(true)) => self.send(&PairFrame::Confirm).await,
                Ok(_) => {
                    self.cancel().await;
                    Err(Stop::Here)
                }
                Err(_) => {
                    self.cancel().await;
                    Err(Stop::Failed(PairFailure::TimedOut))
                }
            },
            frame = self.incoming.recv() => Err(match frame {
                Some(Err(failure)) => failure.into(),
                _ => error("the other device answered out of order"),
            }),
        }
    }

    /// The inviting side: waits for its own user and the joining side's
    /// `Confirm`, in either order. `waiting` runs when its user confirmed first.
    /// Waits a step longer than the joining side, whose clock starts later:
    /// its own timeout should end a pairing its user never confirmed.
    async fn both_confirm(&mut self, answer: oneshot::Receiver<bool>, waiting: impl Fn()) -> Result<(), Stop> {
        let deadline = tokio::time::Instant::now() + CONFIRM_TIMEOUT + STEP_TIMEOUT;
        let mut answer = Some(answer);
        let mut here = false;
        let mut there = false;
        while !(here && there) {
            tokio::select! {
                answered = async { answer.as_mut().expect("guarded").await }, if answer.is_some() => {
                    answer = None;
                    if answered != Ok(true) {
                        self.cancel().await;
                        return Err(Stop::Here);
                    }
                    here = true;
                    if !there {
                        waiting();
                    }
                }
                frame = self.incoming.recv(), if !there => match frame {
                    Some(Ok(PairFrame::Confirm)) => there = true,
                    Some(Err(failure)) => return Err(failure.into()),
                    _ => return Err(error("the other device answered out of order")),
                },
                _ = tokio::time::sleep_until(deadline) => {
                    self.cancel().await;
                    return Err(Stop::Failed(PairFailure::TimedOut));
                }
            }
        }
        Ok(())
    }
}
