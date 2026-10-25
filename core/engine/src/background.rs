//! Background inbound sync: periodic mailbox and control-channel polling,
//! plus accepting direct LAN connections. Broadcasting local changes is the
//! caller's job.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex as AsyncMutex, broadcast};
use tokio::task::JoinHandle;

use stash_transport::{DirectListener, MailboxClient, TransportError};

use crate::Engine;
use crate::sync::{self, SyncError, SyncSummary};

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is before the Unix epoch")
        .as_millis() as u64
}

/// How long an accepted LAN peer may take to send everything and close.
const DIRECT_RECV_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub enum SyncTick {
    MailboxPolled(SyncSummary),
    ControlPolled(SyncSummary),
    DirectReceived(SyncSummary),
    /// Any poll error except `NoRelayConfigured`.
    PollFailed(String),
}

/// Dropping it stops the spawned tasks.
pub struct BackgroundSync {
    poll_handle: JoinHandle<()>,
    accept_handle: Option<JoinHandle<()>>,
    ticks: broadcast::Sender<SyncTick>,
}

impl BackgroundSync {
    pub fn spawn(
        engine: Arc<AsyncMutex<Engine>>,
        mailbox_client: MailboxClient,
        direct_listener: Option<DirectListener>,
        poll_interval: Duration,
    ) -> Self {
        let (ticks, _) = broadcast::channel(64);

        let poll_handle = {
            let engine = Arc::clone(&engine);
            let ticks = ticks.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(poll_interval);
                loop {
                    ticker.tick().await;
                    let now = now_ms();

                    match sync::pull_and_apply_shared(&engine, &mailbox_client, now).await {
                        Ok(summary) => {
                            let _ = ticks.send(SyncTick::MailboxPolled(summary));
                        }
                        // Normal when no relay is configured; don't log every tick.
                        Err(SyncError::Transport(TransportError::NoRelayConfigured)) => {}
                        Err(e) => {
                            eprintln!("stash-engine: mailbox poll failed: {e}");
                            let _ = ticks.send(SyncTick::PollFailed(e.to_string()));
                        }
                    }
                    match sync::pull_and_apply_control_shared(&engine, &mailbox_client, now).await {
                        Ok(summary) => {
                            let _ = ticks.send(SyncTick::ControlPolled(summary));
                        }
                        Err(SyncError::Transport(TransportError::NoRelayConfigured)) => {}
                        Err(e) => {
                            eprintln!("stash-engine: control-channel poll failed: {e}");
                            let _ = ticks.send(SyncTick::PollFailed(e.to_string()));
                        }
                    }
                }
            })
        };

        let accept_handle = direct_listener.map(|listener| {
            let engine = Arc::clone(&engine);
            let ticks = ticks.clone();
            tokio::spawn(async move {
                loop {
                    let (mut conn, _peer_addr) = match listener.accept().await {
                        Ok(accepted) => accepted,
                        Err(e) => {
                            eprintln!("stash-engine: direct listener accept failed, stopping accept loop: {e}");
                            break;
                        }
                    };
                    let engine = Arc::clone(&engine);
                    let ticks = ticks.clone();
                    tokio::spawn(async move {
                        match sync::recv_over_direct_shared(&mut conn, &engine, now_ms(), DIRECT_RECV_TIMEOUT).await {
                            Ok(summary) => {
                                let _ = ticks.send(SyncTick::DirectReceived(summary));
                            }
                            Err(e) => eprintln!("stash-engine: direct connection handling failed: {e}"),
                        }
                    });
                }
            })
        });

        Self {
            poll_handle,
            accept_handle,
            ticks,
        }
    }

    /// Ticks sent before subscribing are missed.
    pub fn subscribe(&self) -> broadcast::Receiver<SyncTick> {
        self.ticks.subscribe()
    }
}

impl Drop for BackgroundSync {
    fn drop(&mut self) {
        self.poll_handle.abort();
        if let Some(handle) = &self.accept_handle {
            handle.abort();
        }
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

        let background = BackgroundSync::spawn(Arc::clone(&b), client.clone(), None, Duration::from_millis(20));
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
    async fn background_sync_accepts_a_direct_connection() {
        let (client, _dir) = spawn_test_relay().await;

        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let b = Engine::new_genesis(DeviceIdentity::generate());
        a.apply_membership_op(&b.own_join_op()).unwrap();
        let b_device_id = b.device_id();

        let b = Arc::new(AsyncMutex::new(b));
        {
            let mut guard = b.lock().await;
            guard.apply_membership_op(&a.own_join_op()).unwrap();
            guard.epoch = a.current_epoch().cloned();
        }

        let listener = DirectListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let background = BackgroundSync::spawn(Arc::clone(&b), client, Some(listener), Duration::from_secs(3600));
        let mut ticks = background.subscribe();

        let op = a
            .add_item(1_700_000_000_000, "via direct accept", Vec::new(), None)
            .unwrap();
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };
        let mut conn = stash_transport::DirectConnection::connect(addr).await.unwrap();
        sync::send_over_direct(&mut conn, &a, b_device_id, &LogEntry::Item(op))
            .await
            .unwrap();
        drop(conn); // close the write side so the accepted connection's read loop can finish

        recv_matching(
            &mut ticks,
            |t| matches!(t, SyncTick::DirectReceived(s) if s.applied > 0),
        )
        .await;

        let guard = b.lock().await;
        assert_eq!(guard.get_item(&item_id).unwrap().text, "via direct accept");
    }

    #[tokio::test]
    async fn a_direct_peer_that_stays_open_does_not_hold_the_engine() {
        let b = Arc::new(AsyncMutex::new(Engine::new_genesis(DeviceIdentity::generate())));
        let listener = DirectListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _background = BackgroundSync::spawn(
            Arc::clone(&b),
            MailboxClient::disabled(),
            Some(listener),
            Duration::from_secs(3600),
        );

        let _open = stash_transport::DirectConnection::connect(addr).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;

        assert!(
            timeout(Duration::from_secs(1), b.lock()).await.is_ok(),
            "an idle LAN peer must not block every other engine call"
        );
    }

    #[tokio::test]
    async fn dropping_background_sync_stops_further_polling() {
        let (client, _dir) = spawn_test_relay().await;
        let b = Engine::new_genesis(DeviceIdentity::generate());
        let b = Arc::new(AsyncMutex::new(b));

        let background = BackgroundSync::spawn(Arc::clone(&b), client, None, Duration::from_millis(10));
        let mut ticks = background.subscribe();
        recv_matching(&mut ticks, |t| matches!(t, SyncTick::MailboxPolled(_))).await;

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

        let background = BackgroundSync::spawn(
            Arc::clone(&b),
            MailboxClient::disabled(),
            None,
            Duration::from_millis(10),
        );
        let mut ticks = background.subscribe();

        let outcome = timeout(Duration::from_millis(100), ticks.recv()).await;
        assert!(
            outcome.is_err(),
            "no relay configured should never produce a MailboxPolled/ControlPolled tick"
        );
    }
}
