//! Pairing by code (technical.md section 7). The joining device shows its
//! request code, a member scans it, and the two run the nearby exchange
//! (`nearby.rs`) through two relay mailboxes from the request's secret: both
//! users compare a 6-digit code before the member admits the device.

use std::sync::{Arc, Weak};
use std::time::Duration;

use stash_crdt::{open_pair_frame, pair_channel_token};
use stash_schema::version::{self, Received};
use stash_schema::{PairFrame, RelayPairFrame, SealedBytes};

use super::nearby::{STEP_TIMEOUT, Tasks};
use super::pair_link::Link;
use super::pairing::read_pair_request;
use super::{Session, SessionError, now_ms};

/// How often a device showing its code checks for a member that scanned it.
const LISTEN_EVERY: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 2000 });

impl Session {
    /// The joining side: answers a member that scanned this device's request
    /// code, through this device's relay. How it goes arrives as
    /// `NearbyEvent`s, as for nearby pairing. Restarts if running.
    pub fn code_listen(self: &Arc<Self>) {
        let task = tokio::spawn(listen_loop(Arc::downgrade(self)));
        self.nearby.lock().unwrap().code_listening = Some(Tasks(vec![task]));
    }

    /// Stops waiting, and cancels a pairing in progress.
    pub fn code_listen_stop(&self) {
        let mut nearby = self.nearby.lock().unwrap();
        nearby.code_listening = None;
        nearby.cancel_unsettled();
    }

    /// The inviting side, for a scanned request code from a device on this
    /// device's relay. `name` is the one the code suggests. How it goes
    /// arrives as `NearbyEvent`s; `nearby_confirm` and `nearby_cancel` answer.
    pub fn code_pair(self: &Arc<Self>, request_bytes: &[u8], name: String) -> Result<(), SessionError> {
        let request = read_pair_request(request_bytes)?;
        if !self.has_relay() {
            return Err(SessionError::Nearby("pairing by code needs a relay".to_string()));
        }
        let client = self.relay();
        let attempt: [u8; 16] = stash_crypto::random_secret()[..16].try_into().unwrap();
        let session = Arc::clone(self);
        self.start_active(move |id, answer| async move {
            let link = Link::relay(client, request.secret, false, attempt, None);
            let result = session.invite(id, link, Some(request.join), &name, answer).await;
            session.end_active(id, result);
        })
        .ok_or_else(|| SessionError::Nearby("already pairing with a device".to_string()))
    }
}

/// Starts an exchange for the newest `Commit` on the relay, for the newest
/// code still answered: older ones are from tries that ended. Stops once this
/// device is in a group.
async fn listen_loop(session: Weak<Session>) {
    loop {
        tokio::time::sleep(LISTEN_EVERY).await;
        let Some(strong) = session.upgrade() else { return };
        // Meanwhile the exchange's own link reads the mailbox.
        if strong.nearby.lock().unwrap().active.is_some() || !strong.has_relay() {
            continue;
        }
        if strong.engine.lock().await.current_epoch().is_some() {
            return;
        }
        let secrets = strong.live_pair_secrets(now_ms());
        if secrets.is_empty() {
            continue;
        }
        let client = strong.relay();
        let tokens: Vec<_> = secrets.iter().map(|secret| pair_channel_token(secret, true)).collect();
        let pulled = match tokio::time::timeout(STEP_TIMEOUT, client.pull_many(&tokens)).await {
            Ok(Ok(pulled)) => pulled,
            Ok(Err(e)) => {
                log::debug!("waiting for a member to scan the code failed: {e}");
                continue;
            }
            Err(_) => continue,
        };
        let commit = secrets.iter().zip(&pulled).find_map(|(secret, frames)| {
            frames
                .iter()
                .rev()
                .filter_map(|bytes| match version::decode::<SealedBytes>(bytes) {
                    Received::Message(sealed) => open_pair_frame(secret, true, &sealed),
                    _ => None,
                })
                .find(|relayed| matches!(relayed.frame, PairFrame::Commit(_)))
                .map(|relayed| (*secret, relayed))
        });
        let Some((secret, RelayPairFrame { attempt, frame })) = commit else {
            continue;
        };
        let joining = Arc::clone(&strong);
        strong.start_active(move |id, answer| async move {
            let link = Link::relay(client, secret, true, attempt, Some(frame));
            let result = joining.join_exchange(id, link, answer).await;
            joining.end_active(id, result);
        });
    }
}
