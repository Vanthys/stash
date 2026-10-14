use super::*;

impl StashHandle {
    pub async fn pairing_request_bytes(&self) -> Result<Vec<u8>, ApiError> {
        let engine = self.engine.lock().await;
        wire::encode(&engine.pair_request()).map_err(err)
    }

    /// Existing-device side of pairing. Admits the new device, broadcasts the join,
    /// and pushes the response to the new device via the relay.
    pub async fn pairing_accept(&self, request_bytes: Vec<u8>) -> Result<PairAcceptResult, ApiError> {
        let request: MembershipOp = wire::decode(&request_bytes).map_err(err)?;
        let new_device_id = match &request {
            MembershipOp::Join { device, .. } => device.device_id.to_vec(),
            _ => Vec::new(),
        };
        let mut engine = self.engine.lock().await;
        let response = engine.accept_pair_request(&request).map_err(err)?;

        if let Err(e) = sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Membership(request.clone())).await {
            eprintln!("stash-bridge: failed to broadcast new member join: {e}");
        }
        drop(engine);
        let mut relay_error = None;
        if let MembershipOp::Join { device, .. } = &request {
            if let Err(e) = sync::deliver_pair_response(&self.mailbox_client, &device.device_id, &response).await {
                eprintln!("stash-bridge: failed to deliver pair response via relay (manual QR/paste still works): {e}");
                relay_error = Some(e.to_string());
            }
            self.emit(StashEvent::MemberJoined(DeviceView {
                device_id: device.device_id.to_vec(),
                is_self: false,
            }));
        }
        Ok(PairAcceptResult {
            device_id: new_device_id,
            response_bytes: wire::encode(&response).map_err(err)?,
            relay_delivered: relay_error.is_none(),
            relay_error,
        })
    }

    /// New-device side of pairing.
    pub async fn pairing_apply_response(&self, response_bytes: Vec<u8>) -> Result<(), ApiError> {
        let response: PairResponse = wire::decode(&response_bytes).map_err(err)?;
        let mut engine = self.engine.lock().await;
        engine.apply_pair_response(&response).map_err(err)
    }

    /// Tells the group the join completed. Call only after the relay settings are final,
    /// since the pair response may switch relays.
    pub async fn pairing_announce(&self) -> Result<(), ApiError> {
        let engine = self.engine.lock().await;
        sync::broadcast(
            &engine,
            &self.mailbox_client,
            &LogEntry::Membership(engine.own_join_op()),
        )
        .await
        .map_err(err)
    }

    /// Whether `device_id` has sent anything valid since the process started.
    pub async fn member_heard_from(&self, device_id: Vec<u8>) -> bool {
        let Ok(id) = <DeviceId>::try_from(device_id.as_slice()) else {
            return false;
        };
        self.engine.lock().await.heard_from(&id)
    }

    /// Checks the relay for a pair response. `Ok(None)` means nothing yet; keep polling.
    pub async fn pairing_poll_response(&self) -> Result<Option<Vec<u8>>, ApiError> {
        let own_id = self.engine.lock().await.device_id();
        let response = sync::poll_pair_response(&self.mailbox_client, &own_id)
            .await
            .map_err(err)?;
        response.map(|r| wire::encode(&r).map_err(err)).transpose()
    }

    pub async fn own_device_id(&self) -> Vec<u8> {
        self.engine.lock().await.device_id().to_vec()
    }
}
