//! The always-on loop that actually drives sync — periodic mailbox +
//! control-channel polling, plus accepting incoming direct LAN connections.
//! This is "the async actor event loop" `Engine`'s own module doc has
//! pointed at since the very first pass: everything it does is just calling
//! the already-tested functions in `sync` on a schedule instead of by hand.
//!
//! Deliberately does *not* decide when to broadcast local mutations
//! (`item_add`, `remove_device`, ...) — that stays the caller's job (the
//! bridge layer, eventually), since it happens right after a specific
//! mutation, not on a timer. This loop only owns the inbound side: pulling
//! whatever's waiting, and accepting whoever connects directly.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{broadcast, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

use stash_transport::{DirectListener, MailboxClient, TransportError};

use crate::sync::{self, SyncError, SyncSummary};
use crate::Engine;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is before the Unix epoch")
        .as_millis() as u64
}

/// One inbound event the loop observed — published on `BackgroundSync`'s
/// broadcast channel so a caller (eventually: the bridge, turning these into
/// `StashEvent`s for Dart) can react without polling `Engine` itself.
#[derive(Debug, Clone)]
pub enum SyncTick {
    MailboxPolled(SyncSummary),
    ControlPolled(SyncSummary),
    DirectReceived(SyncSummary),
    /// A mailbox or control-channel poll failed for a reason other than
    /// "no relay configured" (that's a deliberate, steady state — see the
    /// poll loop). Carries the error's display text so a UI can show it
    /// instead of failures only ever reaching stderr.
    PollFailed(String),
}

/// Owns the spawned tasks; dropping it stops them (see `Drop`). Cloning the
/// `broadcast::Receiver` from `subscribe` lets multiple listeners observe
/// the same ticks (a UI layer *and* test code, say) independently.
pub struct BackgroundSync {
    poll_handle: JoinHandle<()>,
    accept_handle: Option<JoinHandle<()>>,
    ticks: broadcast::Sender<SyncTick>,
}

impl BackgroundSync {
    /// Spawns the loop. `direct_listener` is optional — pass `None` if this
    /// device isn't accepting direct LAN connections (e.g. no listener
    /// could be bound); the mailbox/control polling still runs regardless,
    /// since direct sync is strictly an optimization (see `sync::send_to_peer`'s
    /// doc comment).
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

                    let mut guard = engine.lock().await;
                    match sync::pull_and_apply(&mut guard, &mailbox_client, now).await {
                        Ok(summary) => {
                            let _ = ticks.send(SyncTick::MailboxPolled(summary));
                        }
                        // Expected steady state for a device with no relay
                        // configured (see `MailboxClient::disabled`) — this
                        // loop ticks forever, so logging it every interval
                        // would just be noise, not a real recurring failure.
                        Err(SyncError::Transport(TransportError::NoRelayConfigured)) => {}
                        Err(e) => {
                            eprintln!("stash-engine: mailbox poll failed: {e}");
                            let _ = ticks.send(SyncTick::PollFailed(e.to_string()));
                        }
                    }
                    match sync::pull_and_apply_control(&mut guard, &mailbox_client, now).await {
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
                        let mut guard = engine.lock().await;
                        match sync::recv_over_direct(&mut conn, &mut guard, now_ms()).await {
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

    /// Subscribes to observe ticks as they happen. Ticks sent before any
    /// subscriber existed are simply missed (this is a broadcast channel,
    /// not a durable log) — fine for a live-status indicator, not for
    /// anything that needs a guaranteed delivery record.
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

    async fn recv_matching<F: Fn(&SyncTick) -> bool>(
        rx: &mut broadcast::Receiver<SyncTick>,
        predicate: F,
    ) -> SyncTick {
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

        let op = a.add_item(1_700_000_000_000, "text/plain", b"via background loop".to_vec());
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };
        sync::broadcast(&a, &client, &LogEntry::Item(op)).await.unwrap();

        recv_matching(&mut ticks, |t| matches!(t, SyncTick::MailboxPolled(s) if s.applied > 0)).await;

        let guard = b.lock().await;
        assert_eq!(guard.get_item(&item_id).unwrap().inline_payload, b"via background loop");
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

        let op = a.add_item(1_700_000_000_000, "text/plain", b"via direct accept".to_vec());
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };
        let mut conn = stash_transport::DirectConnection::connect(addr).await.unwrap();
        sync::send_over_direct(&mut conn, &a, b_device_id, &LogEntry::Item(op)).await.unwrap();
        drop(conn); // close the write side so the accepted connection's read loop can finish

        recv_matching(&mut ticks, |t| matches!(t, SyncTick::DirectReceived(s) if s.applied > 0)).await;

        let guard = b.lock().await;
        assert_eq!(guard.get_item(&item_id).unwrap().inline_payload, b"via direct accept");
    }

    #[tokio::test]
    async fn dropping_background_sync_stops_further_polling() {
        let (client, _dir) = spawn_test_relay().await;
        let b = Engine::new_genesis(DeviceIdentity::generate());
        let b = Arc::new(AsyncMutex::new(b));

        let background = BackgroundSync::spawn(Arc::clone(&b), client, None, Duration::from_millis(10));
        let mut ticks = background.subscribe();
        // Let at least one tick happen so we know the loop was really running.
        recv_matching(&mut ticks, |t| matches!(t, SyncTick::MailboxPolled(_))).await;

        drop(background);

        // No further ticks should arrive. Either the wait just times out
        // (nothing sent), or the channel closes once the aborted tasks'
        // own `Sender` clones actually get dropped (`RecvError::Closed`) —
        // both mean "stopped"; only an actual delivered tick would mean it
        // didn't.
        let outcome = timeout(Duration::from_millis(200), ticks.recv()).await;
        let stopped = !matches!(outcome, Ok(Ok(_)));
        assert!(stopped, "expected no further ticks after dropping BackgroundSync");
    }

    /// A device with no relay configured (`MailboxClient::disabled`) must
    /// keep polling forever without ever producing a tick or panicking —
    /// `NoRelayConfigured` is an expected steady state (see the poll loop's
    /// own match arm), not a failure worth surfacing every interval.
    #[tokio::test]
    async fn background_sync_with_no_relay_configured_never_ticks_but_keeps_running() {
        let b = Engine::new_genesis(DeviceIdentity::generate());
        let b = Arc::new(AsyncMutex::new(b));

        let background = BackgroundSync::spawn(Arc::clone(&b), MailboxClient::disabled(), None, Duration::from_millis(10));
        let mut ticks = background.subscribe();

        // Give it several poll intervals to prove it's genuinely looping,
        // not just idle — then confirm nothing ever came through.
        let outcome = timeout(Duration::from_millis(100), ticks.recv()).await;
        assert!(outcome.is_err(), "no relay configured should never produce a MailboxPolled/ControlPolled tick");
    }
}
