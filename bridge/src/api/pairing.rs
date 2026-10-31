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

    /// While joining: shows this device as `name` on the invite screen of
    /// devices on the same network. How a pairing goes arrives as
    /// `StashEvent::Nearby*` events.
    pub async fn nearby_listen(&self, name: String) -> Result<(), ApiError> {
        Ok(self.session.nearby_listen(name).await?)
    }

    pub async fn nearby_listen_stop(&self) {
        self.session.nearby_listen_stop();
    }

    /// On the invite screen: looks for devices waiting to join. The list is
    /// `nearby_pairables`, and `StashEvent::NearbyPairablesChanged` says when
    /// to read it again.
    pub async fn nearby_browse(&self) -> Result<(), ApiError> {
        Ok(self.session.nearby_browse()?)
    }

    pub async fn nearby_browse_stop(&self) {
        self.session.nearby_browse_stop();
    }

    pub async fn nearby_pairables(&self) -> Vec<PairableView> {
        self.session
            .nearby_pairables()
            .into_iter()
            .map(|p| PairableView { id: p.id, name: p.name })
            .collect()
    }

    /// Starts pairing with a device from `nearby_pairables`.
    pub async fn nearby_pair(&self, id: String) -> Result<(), ApiError> {
        Ok(self.session.nearby_pair(&id)?)
    }

    /// The user saw the same code on both devices.
    pub async fn nearby_confirm(&self) {
        self.session.nearby_confirm();
    }

    /// Cancels the pairing in progress. The other device is told.
    pub async fn nearby_cancel(&self) {
        self.session.nearby_cancel();
    }
}
