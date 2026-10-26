use std::sync::Arc;
use std::time::Duration;

use stash_transport::DirectListener;

use super::{Session, SessionError, SessionEvent, SyncPath, now_ms, report_inbound};
use stash_engine::background::{BackgroundSync, SyncTick};
use stash_engine::sync::{self, SyncSummary};

const POLL_INTERVAL: Duration = Duration::from_secs(15);

impl Session {
    /// Starts background sync, replacing any running loop. `direct_listen_addr`
    /// also accepts LAN peers.
    pub async fn start_sync(&self, direct_listen_addr: Option<String>) -> Result<(), SessionError> {
        let listener = match direct_listen_addr {
            Some(addr) => Some(DirectListener::bind(addr).await?),
            None => None,
        };
        let background = BackgroundSync::spawn(
            Arc::clone(&self.engine),
            self.mailbox_client.clone(),
            listener,
            POLL_INTERVAL,
        );

        let mut ticks = background.subscribe();
        let events = self.events.clone();
        let engine = Arc::clone(&self.engine);
        let pending_sync = Arc::clone(&self.pending_sync);
        let removal_reported = Arc::clone(&self.removal_reported);
        tokio::spawn(async move {
            while let Ok(tick) = ticks.recv().await {
                let (path, summary) = match tick {
                    SyncTick::MailboxPolled(s) | SyncTick::ControlPolled(s) => (SyncPath::Relay, s),
                    SyncTick::DirectReceived(s) => (SyncPath::Direct, s),
                    SyncTick::PollFailed(message) => {
                        let _ = events.send(SessionEvent::SyncError(message));
                        continue;
                    }
                };
                if summary.applied > 0 {
                    report_inbound(&engine, &pending_sync, &removal_reported, &events).await;
                }
                let _ = events.send(SessionEvent::SyncCompleted { path, summary });
            }
        });

        *self.background.lock().await = Some(background);
        Ok(())
    }

    pub async fn stop_sync(&self) {
        *self.background.lock().await = None;
    }

    /// Pulls the mailbox and the control channel once.
    pub async fn sync_now(&self) -> Result<SyncSummary, SessionError> {
        let now = now_ms();
        let mailbox = sync::pull_and_apply_shared(&self.engine, &self.mailbox_client, now).await?;
        let control = sync::pull_and_apply_control_shared(&self.engine, &self.mailbox_client, now).await?;
        self.report_inbound().await;
        Ok(SyncSummary {
            applied: mailbox.applied + control.applied,
            rejected: mailbox.rejected + control.rejected,
            incompatible: mailbox.incompatible + control.incompatible,
        })
    }
}
