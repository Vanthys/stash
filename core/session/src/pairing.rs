use stash_schema::version::{self, Received};
use stash_schema::{DeviceId, LogEntry, MembershipOp, PairCode, PairRelay, PairRequest, PairResponse, SealedBytes};

use super::{Outbound, Relay, Sealed, Session, SessionError, SessionEvent, now_ms};
use stash_engine::EngineError;

/// How long a request code is accepted, either way, from when it was made.
pub const PAIR_REQUEST_TTL_MS: u64 = 15 * 60 * 1000;

/// The existing device's side of a pairing by code, for devices on different
/// relays.
#[derive(Debug, Clone)]
pub struct PairAccepted {
    /// `None` if the request wasn't a join.
    pub device_id: Option<DeviceId>,
    /// The response code the new device scans.
    pub response_bytes: Vec<u8>,
}

/// Pairing bytes cross devices as a QR code or pasted text, so they carry the
/// protocol version like every other message and say so when it doesn't match.
fn unwrap_pairing<T>(received: Received<T>) -> Result<T, SessionError> {
    match received {
        Received::Message(message) => Ok(message),
        Received::Incompatible(e) => Err(SessionError::Incompatible(e)),
        Received::Malformed => Err(SessionError::NotAPairingCode),
    }
}

/// Decodes a request code and checks it isn't too old. Too far ahead counts
/// too, or a wrong clock could make a code that never expires.
pub(crate) fn read_pair_request(bytes: &[u8]) -> Result<PairRequest, SessionError> {
    let request: PairRequest = unwrap_pairing(version::decode(bytes))?;
    if now_ms().abs_diff(request.created_at) > PAIR_REQUEST_TTL_MS {
        return Err(SessionError::PairingCodeExpired);
    }
    Ok(request)
}

impl Session {
    /// The new device's code, for the existing device's `code_pair` or
    /// `accept_pairing`. Each has its own secret, which this device stops
    /// answering to after `PAIR_REQUEST_TTL_MS`, also across restarts.
    pub async fn pairing_request(&self) -> Vec<u8> {
        let now = now_ms();
        let request = self.engine.lock().await.pair_request(now);
        // Both writes under one lock, so `forget_pair_requests` can't run between them.
        let mut issued = self.pair_requests.lock().unwrap();
        issued.push((request.secret, now));
        if let Err(e) = self.pair_request_store.add(&request.secret, now) {
            log::warn!("failed to keep the pairing code for a restart: {e}");
        }
        drop(issued);
        version::encode(&request)
    }

    /// The secrets of the request codes still answered at `now`, newest first.
    pub(crate) fn live_pair_secrets(&self, now: u64) -> Vec<[u8; 32]> {
        let mut issued = self.pair_requests.lock().unwrap();
        let before = issued.len();
        issued.retain(|(_, created_at)| now.saturating_sub(*created_at) <= PAIR_REQUEST_TTL_MS);
        if issued.len() < before
            && let Err(e) = self
                .pair_request_store
                .remove_before(now.saturating_sub(PAIR_REQUEST_TTL_MS))
        {
            log::warn!("failed to drop expired pairing codes: {e}");
        }
        issued.iter().rev().map(|(secret, _)| *secret).collect()
    }

    /// Once this device joined, no code it showed is answered again.
    pub(crate) fn forget_pair_requests(&self) {
        let mut issued = self.pair_requests.lock().unwrap();
        issued.clear();
        if let Err(e) = self.pair_request_store.clear() {
            log::warn!("failed to drop the pairing codes after joining: {e}");
        }
    }

    /// For a new device on another relay, or none: admits it right away and
    /// returns the response code it scans, sealed under the request's secret
    /// with this device's relay inside. Both codes go screen to screen, which
    /// is what tells each side it has the right device.
    pub async fn accept_pairing(&self, request_bytes: &[u8]) -> Result<PairAccepted, SessionError> {
        let request = read_pair_request(request_bytes)?;
        let response = self.admit(&request.join).await?;
        let device_id = match &request.join {
            MembershipOp::Join { device, .. } => Some(device.device_id),
            _ => None,
        };
        let relay = self.connection.read().unwrap().relay.clone().map(|relay| PairRelay {
            url: relay.url,
            passphrase: relay.passphrase,
        });
        let sealed =
            stash_crdt::seal_pair_code(&request.secret, &PairCode { response, relay }).map_err(EngineError::from)?;
        Ok(PairAccepted {
            device_id,
            response_bytes: version::encode(&sealed),
        })
    }

    /// Admits the new device and broadcasts its join. The response still has
    /// to reach it.
    pub(crate) async fn admit(&self, request: &MembershipOp) -> Result<PairResponse, SessionError> {
        let (response, sealed) = {
            let mut engine = self.engine.lock().await;
            let response = engine.accept_pair_request(request)?;
            let sealed = engine.seal_for_all_members(&LogEntry::Membership(request.clone()));
            (response, sealed)
        };
        self.membership_changed();
        self.send_membership(sealed.map(Outbound::Mailbox), "new member join")
            .await;
        if let MembershipOp::Join { device, .. } = request {
            self.emit(SessionEvent::MemberJoined(device.device_id));
        }
        Ok(response)
    }

    /// The new device's side: joins the group in a response code from
    /// `accept_pairing`. Returns the inviter's relay, which `join` moves to.
    pub async fn apply_pair_response(&self, response_bytes: &[u8]) -> Result<Option<Relay>, SessionError> {
        let sealed: SealedBytes = unwrap_pairing(version::decode(response_bytes))?;
        let code = self
            .live_pair_secrets(now_ms())
            .iter()
            .find_map(|secret| stash_crdt::open_pair_code(secret, &sealed))
            .ok_or(SessionError::WrongPairingCode)?;
        self.engine.lock().await.apply_pair_response(&code.response)?;
        self.forget_pair_requests();
        Ok(code.relay.map(|relay| Relay {
            url: relay.url,
            passphrase: relay.passphrase,
        }))
    }

    /// Tells the group the join completed. Call only after the relay settings
    /// are final, since the pair response may switch relays.
    pub async fn announce_join(&self) -> Result<(), SessionError> {
        self.deliver(Outbound::Mailbox(self.seal_own_join().await?)).await?;
        Ok(())
    }

    /// Like `announce_join`, but an announcement the relay didn't take is
    /// sent again with the next sync.
    pub(crate) async fn announce_join_or_retry(&self) {
        let sealed = self.seal_own_join().await;
        self.send_membership(sealed.map(Outbound::Mailbox), "join announcement")
            .await;
    }

    async fn seal_own_join(&self) -> Result<Sealed, EngineError> {
        let engine = self.engine.lock().await;
        engine.seal_for_all_members(&LogEntry::Membership(engine.own_join_op()))
    }

    /// Whether `device_id` has sent anything valid since the process started.
    pub async fn heard_from(&self, device_id: &DeviceId) -> bool {
        self.engine.lock().await.heard_from(device_id)
    }
}
