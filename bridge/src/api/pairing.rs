use super::*;

impl StashHandle {
    pub async fn pairing_request_bytes(&self) -> Result<Vec<u8>, ApiError> {
        Ok(self.session.pairing_request().await)
    }

    /// Existing-device side of pairing. Admits the new device, broadcasts the join,
    /// and pushes the response to the new device via the relay.
    pub async fn pairing_accept(&self, request_bytes: Vec<u8>) -> Result<PairAcceptResult, ApiError> {
        let accepted = self.session.accept_pairing(&request_bytes).await?;
        Ok(PairAcceptResult {
            device_id: accepted.device_id.map(|id| id.to_vec()).unwrap_or_default(),
            response_bytes: accepted.response_bytes,
            relay_delivered: accepted.relay_error.is_none(),
            relay_error: accepted.relay_error,
        })
    }

    /// New-device side of pairing.
    pub async fn pairing_apply_response(&self, response_bytes: Vec<u8>) -> Result<(), ApiError> {
        Ok(self.session.apply_pair_response(&response_bytes).await?)
    }

    /// Tells the group the join completed. Call only after the relay settings are final,
    /// since the pair response may switch relays.
    pub async fn pairing_announce(&self) -> Result<(), ApiError> {
        Ok(self.session.announce_join().await?)
    }

    /// Whether `device_id` has sent anything valid since the process started.
    pub async fn member_heard_from(&self, device_id: Vec<u8>) -> bool {
        match to_device_id(device_id) {
            Ok(id) => self.session.heard_from(&id).await,
            Err(_) => false,
        }
    }

    /// Checks the relay for a pair response. `Ok(None)` means nothing yet; keep polling.
    pub async fn pairing_poll_response(&self) -> Result<Option<Vec<u8>>, ApiError> {
        Ok(self.session.poll_pair_response().await?)
    }

    pub async fn own_device_id(&self) -> Vec<u8> {
        self.session.device_id().await.to_vec()
    }
}
