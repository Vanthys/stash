use super::*;

impl StashHandle {
    pub async fn pairing_request_bytes(&self) -> Result<Vec<u8>, ApiError> {
        Ok(self.session.pairing_request().await)
    }

    /// Existing-device side of pairing by code, for a new device on another
    /// relay or none: admits it right away, broadcasts the join, re-sends
    /// every item in the background, and returns the response code it scans.
    pub async fn pairing_accept(&self, request_bytes: Vec<u8>) -> Result<PairAcceptResult, ApiError> {
        let accepted = self.session.accept_pairing_and_resync(&request_bytes).await?;
        Ok(PairAcceptResult {
            device_id: accepted.device_id.map(|id| id_string(&id)).unwrap_or_default(),
            response_bytes: accepted.response_bytes,
        })
    }

    /// Existing-device side of pairing by code, for a new device on this
    /// device's relay: both show a code to compare, as for nearby pairing.
    /// Answered with `nearby_confirm` or `nearby_cancel`; how it goes arrives
    /// as `StashEvent::Nearby*` events. `name` is the one the code suggests.
    pub async fn pairing_code_pair(&self, request_bytes: Vec<u8>, name: String) -> Result<(), ApiError> {
        Ok(self.session.code_pair(&request_bytes, name)?)
    }

    /// New-device side of pairing by code: while its code shows, answers a
    /// member that scanned it, through this device's relay.
    pub async fn pairing_code_listen(&self) {
        self.session.code_listen();
    }

    pub async fn pairing_code_listen_stop(&self) {
        self.session.code_listen_stop();
    }

    /// New-device side of a response code from `pairing_accept`: joins the
    /// group, moves to the inviter's relay, which the code carries, and tells
    /// the group. Returns that relay, to save.
    pub async fn pairing_join(&self, response_bytes: Vec<u8>) -> Result<PairJoinResult, ApiError> {
        let relay = self.session.join(&response_bytes).await?;
        Ok(PairJoinResult {
            relay_url: relay.as_ref().map(|r| r.url.clone()),
            relay_passphrase: relay.and_then(|r| r.passphrase),
        })
    }

    /// Whether `device_id` has sent anything valid since the process started.
    pub async fn member_heard_from(&self, device_id: String) -> bool {
        match to_device_id(device_id) {
            Ok(id) => self.session.heard_from(&id).await,
            Err(_) => false,
        }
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
