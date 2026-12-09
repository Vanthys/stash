use std::sync::Arc;
use std::time::Duration;

use stash_schema::{DeviceId, ItemId, LogEntry, RelayUse, Transports};
use tokio::sync::broadcast::error::RecvError;

use super::{Outbound, Paused, Session, SessionError, SessionEvent, SyncPath, now_ms};
use stash_engine::background::{BackgroundSync, SyncTick};
use stash_engine::sync::{self, SyncSummary};

const POLL_INTERVAL: Duration = Duration::from_secs(15);

impl Session {
    /// Starts polling the relay, replacing any running loop, and tells the
    /// members. LAN peers are served by `start_lan`.
    pub async fn start_sync(self: &Arc<Self>) -> Result<(), SessionError> {
        self.run_sync().await;
        self.announce_transports_soon();
        Ok(())
    }

    pub(crate) async fn run_sync(self: &Arc<Self>) {
        let mut running = self.background.lock().await;
        let background = BackgroundSync::spawn(Arc::clone(&self.engine), self.relay(), POLL_INTERVAL);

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
                    SyncTick::PollFailed(message) => {
                        session.emit(SessionEvent::SyncError(message));
                        continue;
                    }
                    SyncTick::PassphraseRejected => {
                        session.emit(SessionEvent::RelayPassphraseRejected);
                        continue;
                    }
                };
                if summary.applied > 0 {
                    session.report_inbound().await;
                }
                session.run_transfers_soon();
                session.reconcile_soon();
                session.emit(SessionEvent::SyncCompleted { path, summary });
            }
        });

        *running = Some(background);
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

    /// Stops polling the relay and tells the members, which then hold what
    /// they'd have sent through it.
    pub async fn stop_sync(self: &Arc<Self>) {
        *self.background.lock().await = None;
        self.announce_transports_soon();
    }

    /// Stops relay polling and the LAN while the app can't use the network,
    /// without telling the members: the relay mailbox is still read on
    /// `resume`.
    pub async fn pause(&self) {
        let mut paused = self.paused.lock().await;
        if paused.is_some() {
            return;
        }
        let polling = self.background.lock().await.take().is_some();
        let lan = self.lan.lock().await.take().is_some();
        if lan {
            self.peers.lock().unwrap().clear();
            self.emit(SessionEvent::NearbyChanged);
        }
        *paused = Some(Paused { lan, polling });
    }

    /// Restarts what `pause` stopped. If the LAN doesn't start again, it
    /// stays off, the members are told, and this errors.
    pub async fn resume(self: &Arc<Self>) -> Result<(), SessionError> {
        let mut paused = self.paused.lock().await;
        let Some(stopped) = paused.take() else {
            return Ok(());
        };
        if stopped.polling {
            self.run_sync().await;
        }
        let lan = if stopped.lan {
            self.start_lan_with(true).await
        } else {
            Ok(())
        };
        drop(paused);
        if lan.is_err() {
            self.announce_transports_soon();
        }
        lan
    }

    /// What this device tells the members. While paused, what it will do once resumed.
    pub(crate) async fn own_transports(&self) -> Transports {
        let paused = *self.paused.lock().await;
        let (lan, polling) = match paused {
            Some(paused) => (paused.lan, paused.polling),
            None => (self.lan.lock().await.is_some(), self.background.lock().await.is_some()),
        };
        let relay = match (self.has_relay(), polling) {
            (false, _) => RelayUse::None,
            (true, false) => RelayUse::Configured,
            (true, true) => RelayUse::Polling,
        };
        self.engine.lock().await.stamp_own_transports(lan, relay, now_ms())
    }

    /// `announce_transports` to every member, in the background: the relay
    /// may not answer.
    pub(crate) fn announce_transports_soon(self: &Arc<Self>) {
        let session = Arc::clone(self);
        tokio::spawn(async move { session.announce_transports(None).await });
    }

    /// Tells every member, or just `only`, where this device looks for
    /// changes. Over the control channel, which members on another epoch
    /// can still open.
    pub(crate) async fn announce_transports(&self, only: Option<DeviceId>) {
        let _in_order = self.announcing.lock().await;
        let entry = LogEntry::Transports(self.own_transports().await);
        let engine = self.engine.lock().await;
        let sealed = match only {
            Some(device_id) => engine
                .seal_for_control(now_ms(), device_id, &entry)
                .map(|envelope| vec![(device_id, envelope)]),
            None => engine.seal_for_control_all_members(now_ms(), &entry),
        };
        drop(engine);
        self.send_membership(sealed.map(Outbound::Control), "transports").await;
    }

    /// Pulls the mailbox and the control channel once if there's a relay,
    /// catches up every nearby peer, even one passed over for now, then
    /// retries any outbound messages and items that failed earlier, and
    /// sends the members a digest if one is due, or if the pull brought item
    /// changes: a member holding them for this device learns they arrived. A
    /// rotation from the control channel moves this device to a new mailbox,
    /// so that one is pulled too. The old one goes first: once moved, it's
    /// never read again. A failed pull still does the rest, then errors.
    pub async fn sync_now(&self) -> Result<SyncSummary, SessionError> {
        let pulled = if self.has_relay() {
            self.pull_relay().await
        } else {
            Ok(SyncSummary::default())
        };
        // Not digests or lists, or two devices syncing by hand would answer
        // each other's digests forever.
        let brought_items = self.engine.lock().await.has_remote_changes();
        self.report_inbound().await;

        let nearby: Vec<DeviceId> = self.peers.lock().unwrap().keys().copied().collect();
        for device_id in nearby {
            if let Some(peer) = self.peers.lock().unwrap().get_mut(&device_id) {
                peer.retry_now();
            }
            self.send_catch_up(device_id).await;
        }

        // Retry outbound membership messages and unsynced items so the user
        // doesn't have to wait for the background ticker after tapping "Sync Now".
        self.resend_membership().await;
        let unsynced: Vec<ItemId> = self.pending_sync.lock().unwrap().iter().copied().collect();
        for item_id in unsynced {
            self.sync_item(item_id).await;
        }
        if self.has_relay() {
            self.run_transfers().await;
            if brought_items {
                self.send_digests().await;
            } else {
                self.send_digests_if_due().await;
            }
            self.request_wanted().await;
        }
        pulled
    }

    async fn pull_relay(&self) -> Result<SyncSummary, SessionError> {
        let now = now_ms();
        let epoch_before = self.epoch().await;
        let mut pulls = vec![
            sync::pull_and_apply_shared(&self.engine, &self.relay(), now).await?,
            sync::pull_and_apply_control_shared(&self.engine, &self.relay(), now).await?,
        ];
        if self.epoch().await != epoch_before {
            pulls.push(sync::pull_and_apply_shared(&self.engine, &self.relay(), now).await?);
        }
        Ok(pulls
            .into_iter()
            .fold(SyncSummary::default(), |total, pull| SyncSummary {
                applied: total.applied + pull.applied,
                rejected: total.rejected + pull.rejected,
                incompatible: total.incompatible + pull.incompatible,
            }))
    }

    pub(crate) async fn epoch(&self) -> Option<u64> {
        self.engine.lock().await.current_epoch().map(|e| e.epoch)
    }
}
