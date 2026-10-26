use std::sync::Arc;
use std::time::Duration;

use stash_schema::ItemId;
use stash_transport::DirectListener;
use tokio::sync::broadcast::error::RecvError;

use super::{Session, SessionError, SessionEvent, SyncPath, now_ms};
use stash_engine::background::{BackgroundSync, SyncTick};
use stash_engine::sync::{self, SyncSummary};

const POLL_INTERVAL: Duration = Duration::from_secs(15);

impl Session {
    /// Starts background sync, replacing any running loop. `direct_listen_addr`
    /// also accepts LAN peers.
    pub async fn start_sync(self: &Arc<Self>, direct_listen_addr: Option<String>) -> Result<(), SessionError> {
        let mut running = self.background.lock().await;
        // Frees the LAN listener's address before binding it again.
        *running = None;
        let listener = match &direct_listen_addr {
            Some(addr) => Some(DirectListener::bind(addr.as_str()).await?),
            None => None,
        };
        let background = BackgroundSync::spawn(Arc::clone(&self.engine), self.relay(), listener, POLL_INTERVAL);

        let mut ticks = background.subscribe();
        // Weak: the session owns the loop, which would otherwise keep it alive.
        let session = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let tick = match ticks.recv().await {
                    Ok(tick) => tick,
                    // Missed ticks only summarize; the engine has what they applied.
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                };
                let Some(session) = session.upgrade() else { break };
                let (path, summary) = match tick {
                    SyncTick::MailboxPolled(s) => {
                        // The relay answers again, so retry what didn't reach it.
                        session.retry_unsent();
                        (SyncPath::Relay, s)
                    }
                    SyncTick::ControlPolled(s) => (SyncPath::Relay, s),
                    SyncTick::DirectReceived(s) => (SyncPath::Direct, s),
                    SyncTick::PollFailed(message) => {
                        session.emit(SessionEvent::SyncError(message));
                        continue;
                    }
                };
                if summary.applied > 0 {
                    session.report_inbound().await;
                }
                session.emit(SessionEvent::SyncCompleted { path, summary });
            }
        });

        *running = Some((background, direct_listen_addr));
        Ok(())
    }

    /// Re-sends, in the background, the membership messages and items that
    /// failed to go out.
    fn retry_unsent(self: &Arc<Self>) {
        let unsynced: Vec<ItemId> = self.pending_sync.lock().unwrap().iter().copied().collect();
        if unsynced.is_empty() && self.unsent.lock().unwrap().is_empty() {
            return;
        }
        let session = Arc::clone(self);
        tokio::spawn(async move {
            session.resend_membership().await;
            for item_id in unsynced {
                session.sync_item(item_id).await;
            }
        });
    }

    pub async fn stop_sync(&self) {
        *self.background.lock().await = None;
    }

    /// Pulls the mailbox and the control channel once, then retries any
    /// outbound messages and items that failed earlier. A rotation from the
    /// control channel moves this device to a new mailbox, so that one is
    /// pulled too. The old one goes first: once moved, it's never read again.
    pub async fn sync_now(&self) -> Result<SyncSummary, SessionError> {
        let now = now_ms();
        let epoch_before = self.epoch().await;
        let mut pulls = vec![
            sync::pull_and_apply_shared(&self.engine, &self.relay(), now).await?,
            sync::pull_and_apply_control_shared(&self.engine, &self.relay(), now).await?,
        ];
        if self.epoch().await != epoch_before {
            pulls.push(sync::pull_and_apply_shared(&self.engine, &self.relay(), now).await?);
        }
        self.report_inbound().await;

        // Retry outbound membership messages and unsynced items so the user
        // doesn't have to wait for the background ticker after tapping "Sync Now".
        self.resend_membership().await;
        let unsynced: Vec<ItemId> = self.pending_sync.lock().unwrap().iter().copied().collect();
        for item_id in unsynced {
            self.sync_item(item_id).await;
        }

        Ok(pulls
            .into_iter()
            .fold(SyncSummary::default(), |total, pull| SyncSummary {
                applied: total.applied + pull.applied,
                rejected: total.rejected + pull.rejected,
                incompatible: total.incompatible + pull.incompatible,
            }))
    }

    async fn epoch(&self) -> Option<u64> {
        self.engine.lock().await.current_epoch().map(|e| e.epoch)
    }
}
