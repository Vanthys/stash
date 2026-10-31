use stash_schema::version::{self, Received};
use stash_schema::{DeviceId, LogEntry, MembershipOp, PairResponse};

use super::{Outbound, Sealed, Session, SessionError, SessionEvent};
use stash_engine::{EngineError, sync};

/// The existing device's side of a pairing.
#[derive(Debug, Clone)]
pub struct PairAccepted {
    /// `None` if the request wasn't a join.
    pub device_id: Option<DeviceId>,
    /// For the manual QR or paste fallback.
    pub response_bytes: Vec<u8>,
    /// Why the response didn't go out over the relay. `None` if it did.
    pub relay_error: Option<String>,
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

impl Session {
    /// The new device's code, for the existing device's `accept_pairing`.
    pub async fn pairing_request(&self) -> Vec<u8> {
        version::encode(&self.engine.lock().await.pair_request())
    }

    /// Admits the new device, broadcasts the join, and sends it the response
    /// over the relay.
    pub async fn accept_pairing(&self, request_bytes: &[u8]) -> Result<PairAccepted, SessionError> {
        let request: MembershipOp = unwrap_pairing(version::decode(request_bytes))?;
        let response = self.admit(&request).await?;

        let mut device_id = None;
        let mut relay_error = None;
        if let MembershipOp::Join { device, .. } = &request {
            device_id = Some(device.device_id);
            if let Err(e) = sync::deliver_pair_response(&self.relay(), &device.device_id, &response).await {
                log::warn!("failed to deliver pair response via relay (manual QR/paste still works): {e}");
                relay_error = Some(e.to_string());
            }
        }
        Ok(PairAccepted {
            device_id,
            response_bytes: version::encode(&response),
            relay_error,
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

    /// The new device's side: joins the group in the response.
    pub async fn apply_pair_response(&self, response_bytes: &[u8]) -> Result<(), SessionError> {
        let response: PairResponse = unwrap_pairing(version::decode(response_bytes))?;
        Ok(self.engine.lock().await.apply_pair_response(&response)?)
    }

    /// Checks the relay for a pair response. `Ok(None)` means nothing yet; keep
    /// polling. The newest entry that verifies wins, since showing the code
    /// again sends a fresher one. Entries that don't verify are skipped.
    pub async fn poll_pair_response(&self) -> Result<Option<Vec<u8>>, SessionError> {
        let own_id = self.engine.lock().await.device_id();
        let responses = sync::poll_pair_responses(&self.relay(), &own_id).await?;
        let engine = self.engine.lock().await;
        for response in responses.into_iter().rev() {
            match engine.check_pair_response(&response) {
                Ok(()) => return Ok(Some(version::encode(&response))),
                Err(e) => log::warn!("skipped a pair response that doesn't verify: {e}"),
            }
        }
        Ok(None)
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
