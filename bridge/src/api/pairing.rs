use super::*;

impl StashHandle {
    pub async fn pairing_request_bytes(&self) -> Result<Vec<u8>, ApiError> {
        Ok(self.session.pairing_request().await)
    }

    /// Existing-device side of pairing. Admits the new device, broadcasts the
    /// join, pushes the response to it via the relay, and re-sends every item
    /// in the background so it gets the older ones too.
    pub async fn pairing_accept(&self, request_bytes: Vec<u8>) -> Result<PairAcceptResult, ApiError> {
        let accepted = self.session.accept_pairing_and_resync(&request_bytes).await?;
        Ok(PairAcceptResult {
            device_id: accepted.device_id.map(|id| id_string(&id)).unwrap_or_default(),
            response_bytes: accepted.response_bytes,
            relay_delivered: accepted.relay_error.is_none(),
            relay_error: accepted.relay_error,
        })
    }

    /// New-device side of pairing: joins the group, moves to the group's relay
    /// if `relay_url` is set, and tells the group.
    pub async fn pairing_join(
        &self,
        response_bytes: Vec<u8>,
        relay_url: Option<String>,
        relay_passphrase: Option<String>,
    ) -> Result<(), ApiError> {
        let relay = to_relay(relay_url, relay_passphrase);
        Ok(self.session.join(&response_bytes, relay).await?)
    }

    /// Whether `device_id` has sent anything valid since the process started.
    pub async fn member_heard_from(&self, device_id: String) -> bool {
        match to_device_id(device_id) {
            Ok(id) => self.session.heard_from(&id).await,
            Err(_) => false,
        }
    }

    /// Checks the relay for a pair response. `Ok(None)` means nothing yet; keep polling.
    pub async fn pairing_poll_response(&self) -> Result<Option<Vec<u8>>, ApiError> {
        Ok(self.session.poll_pair_response().await?)
    }

    pub async fn own_device_id(&self) -> String {
        id_string(&self.session.device_id().await)
    }
}
