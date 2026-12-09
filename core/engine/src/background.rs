//! Background inbound sync from the relay: periodic mailbox and
//! control-channel polling. Broadcasting local changes is the caller's job,
//! and LAN peers are served by the session's LAN service.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex as AsyncMutex, broadcast};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

use stash_transport::{MailboxClient, TransportError};

use crate::Engine;
use crate::sync::{self, SyncError, SyncSummary};

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is before the Unix epoch")
        .as_millis() as u64
}

#[derive(Debug, Clone)]
pub enum SyncTick {
    MailboxPolled(SyncSummary),
    ControlPolled(SyncSummary),
    /// Any poll error except `NoRelayConfigured` and a rejected passphrase.
    PollFailed(String),
    /// The relay refused this device's passphrase, or wants one it didn't get.
    PassphraseRejected,
}

/// Dropping it stops the spawned tasks.
pub struct BackgroundSync {
    poll_handle: JoinHandle<()>,
    ticks: broadcast::Sender<SyncTick>,
}

impl BackgroundSync {
    pub fn spawn(engine: Arc<AsyncMutex<Engine>>, mailbox_client: MailboxClient, poll_interval: Duration) -> Self {
        let (ticks, _) = broadcast::channel(64);

        let poll_handle = {
            let engine = Arc::clone(&engine);
            let ticks = ticks.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(poll_interval);
                // After the process was frozen (a locked phone), poll once
                // instead of catching up on every missed tick at once.
                ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
                loop {
                    ticker.tick().await;
                    let now = now_ms();

                    match sync::pull_and_apply_shared(&engine, &mailbox_client, now).await {
                        Ok(summary) => {
                            let _ = ticks.send(SyncTick::MailboxPolled(summary));
                        }
                        // Normal when no relay is configured; don't log every tick.
                        Err(SyncError::Transport(TransportError::NoRelayConfigured)) => {}
                        Err(e) if e.is_passphrase_rejected() => {
                            let _ = ticks.send(SyncTick::PassphraseRejected);
                        }
                        Err(e) => {
                            log::debug!("mailbox poll failed: {e}");
                            let _ = ticks.send(SyncTick::PollFailed(e.to_string()));
                        }
                    }
                    match sync::pull_and_apply_control_shared(&engine, &mailbox_client, now).await {
                        Ok(summary) => {
                            let _ = ticks.send(SyncTick::ControlPolled(summary));
                        }
                        Err(SyncError::Transport(TransportError::NoRelayConfigured)) => {}
                        Err(e) if e.is_passphrase_rejected() => {
                            let _ = ticks.send(SyncTick::PassphraseRejected);
                        }
                        Err(e) => {
                            log::debug!("control-channel poll failed: {e}");
                            let _ = ticks.send(SyncTick::PollFailed(e.to_string()));
                        }
                    }
                }
            })
        };

        Self { poll_handle, ticks }
    }

    /// Ticks sent before subscribing are missed.
    pub fn subscribe(&self) -> broadcast::Receiver<SyncTick> {
        self.ticks.subscribe()
    }
}

impl Drop for BackgroundSync {
    fn drop(&mut self) {
        self.poll_handle.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_crypto::DeviceIdentity;
    use stash_schema::{ItemOp, LogEntry};
    use tokio::time::timeout;

    async fn spawn_test_relay() -> (MailboxClient, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = stash_server::AppState::open(dir.path()).unwrap();
        let router = stash_server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (MailboxClient::new(format!("http://{addr}")), dir)
    }

    async fn recv_matching<F: Fn(&SyncTick) -> bool>(rx: &mut broadcast::Receiver<SyncTick>, predicate: F) -> SyncTick {
        timeout(Duration::from_secs(5), async {
            loop {
                let tick = rx.recv().await.unwrap();
                if predicate(&tick) {
                    return tick;
                }
            }
        })
        .await
        .expect("expected tick did not arrive in time")
    }

    #[tokio::test]
    async fn background_sync_picks_up_a_relay_delivered_item() {
        let (client, _dir) = spawn_test_relay().await;

        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let b = Engine::new_genesis(DeviceIdentity::generate());
        a.apply_membership_op(&b.own_join_op()).unwrap();

        let b = Arc::new(AsyncMutex::new(b));
        {
            let mut guard = b.lock().await;
            guard.apply_membership_op(&a.own_join_op()).unwrap();
            guard.epoch = a.current_epoch().cloned();
        }

        let background = BackgroundSync::spawn(Arc::clone(&b), client.clone(), Duration::from_millis(20));
        let mut ticks = background.subscribe();

        let op = a
            .add_item(1_700_000_000_000, "via background loop", Vec::new(), None)
            .unwrap();
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };
        sync::broadcast(&a, &client, &LogEntry::Item(op)).await.unwrap();

        recv_matching(&mut ticks, |t| matches!(t, SyncTick::MailboxPolled(s) if s.applied > 0)).await;

        let guard = b.lock().await;
        assert_eq!(guard.get_item(&item_id).unwrap().text, "via background loop");
    }

    #[tokio::test]
    async fn dropping_background_sync_stops_further_polling() {
        let (client, _dir) = spawn_test_relay().await;
        let b = Engine::new_genesis(DeviceIdentity::generate());
        let b = Arc::new(AsyncMutex::new(b));

        let background = BackgroundSync::spawn(Arc::clone(&b), client, Duration::from_millis(10));
        let mut ticks = background.subscribe();
        // The last tick of a round.
        recv_matching(&mut ticks, |t| matches!(t, SyncTick::ControlPolled(_))).await;

        drop(background);

        // Timeout or `Closed` both mean stopped; only a delivered tick fails.
        let outcome = timeout(Duration::from_millis(200), ticks.recv()).await;
        let stopped = !matches!(outcome, Ok(Ok(_)));
        assert!(stopped, "expected no further ticks after dropping BackgroundSync");
    }

    #[tokio::test]
    async fn background_sync_with_no_relay_configured_never_ticks_but_keeps_running() {
        let b = Engine::new_genesis(DeviceIdentity::generate());
        let b = Arc::new(AsyncMutex::new(b));

        let background = BackgroundSync::spawn(Arc::clone(&b), MailboxClient::disabled(), Duration::from_millis(10));
        let mut ticks = background.subscribe();

        let outcome = timeout(Duration::from_millis(100), ticks.recv()).await;
        assert!(
            outcome.is_err(),
            "no relay configured should never produce a MailboxPolled/ControlPolled tick"
        );
    }
}
