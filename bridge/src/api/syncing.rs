use super::*;

impl StashHandle {
    /// Starts background sync, replacing any running loop. `direct_listen_addr` also accepts LAN peers.
    pub async fn sync_start(&self, direct_listen_addr: Option<String>) -> Result<(), ApiError> {
        let listener = match direct_listen_addr {
            Some(addr) => Some(DirectListener::bind(addr).await.map_err(err)?),
            None => None,
        };
        let background = BackgroundSync::spawn(
            Arc::clone(&self.engine),
            self.mailbox_client.clone(),
            listener,
            Duration::from_secs(15),
        );

        let mut ticks = background.subscribe();
        let events = self.events.clone();
        let engine = Arc::clone(&self.engine);
        let removal_reported = Arc::clone(&self.removal_reported);
        tokio::spawn(async move {
            while let Ok(tick) = ticks.recv().await {
                let (path, summary) = match tick {
                    SyncTick::MailboxPolled(s) => (SyncPathView::Relay, s),
                    SyncTick::ControlPolled(s) => (SyncPathView::Relay, s),
                    SyncTick::DirectReceived(s) => (SyncPathView::Direct, s),
                    SyncTick::PollFailed(message) => {
                        let _ = events.send(StashEvent::SyncError { message });
                        continue;
                    }
                };
                if summary.applied > 0 {
                    report_removal(&*engine.lock().await, &removal_reported, &events);
                }
                let _ = events.send(StashEvent::SyncCompleted {
                    path,
                    summary: summary.into(),
                });
            }
        });

        *self.background.lock().await = Some(background);
        Ok(())
    }

    pub async fn sync_stop(&self) {
        *self.background.lock().await = None;
    }

    pub async fn sync_now(&self) -> Result<SyncSummaryView, ApiError> {
        let mut engine = self.engine.lock().await;
        let now = now_ms();
        let mailbox = sync::pull_and_apply(&mut engine, &self.mailbox_client, now)
            .await
            .map_err(err)?;
        let control = sync::pull_and_apply_control(&mut engine, &self.mailbox_client, now)
            .await
            .map_err(err)?;
        self.report_removal(&engine);
        Ok(SyncSummaryView {
            applied: mailbox.applied + control.applied,
            rejected: mailbox.rejected + control.rejected,
            incompatible: mailbox.incompatible + control.incompatible,
        })
    }

    /// Event stream for Rust callers. Private so FRB skips it.
    #[allow(dead_code)] // Only used by tests.
    pub(super) fn events_stream(&self) -> impl futures_core::Stream<Item = StashEvent> {
        let mut rx = self.events.subscribe();
        async_stream::stream! {
            loop {
                match rx.recv().await {
                    Ok(event) => yield event,
                    Err(broadcast::error::RecvError::Closed) => break,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        }
    }

    /// Must stay `async`: `#[frb(sync)]` runs without a Tokio runtime, so `tokio::spawn` would panic.
    pub async fn subscribe_events(&self, sink: StreamSink<StashEvent>) {
        let mut rx = self.events.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        if sink.add(event).is_err() {
                            break; // Dart side unsubscribed / stream closed.
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        });
    }
}
