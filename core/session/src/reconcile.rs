//! Repairs what the relay lost. The relay drops messages that are old or
//! over its limits, so every device now and then sends the members a digest
//! of what it holds, and they work out and fetch what differs, a few items
//! at a time. A lost message only delays that until the next digest. See
//! technical.md section 6.
//!
//! All of it goes straight to the relay: nearby members get a full catch-up
//! over the LAN instead, and nothing here is worth holding for later.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use stash_crdt::reconcile::bucket_of;
use stash_engine::Reconcile;
use stash_engine::sync;
use stash_schema::{DeviceId, IdEntry, ItemId, ItemOp, LogEntry};

use super::{Session, now_ms};

/// Between digests, unless the relay keeps messages for less than three of these.
const DIGEST_INTERVAL: Duration = Duration::from_secs(30 * 60);
const MIN_DIGEST_INTERVAL: Duration = Duration::from_secs(60);

/// Buckets listed in answer to one digest. The rest follow the next one.
const MAX_LISTS: usize = 16;
const MAX_LIST_ENTRIES: usize = 2000;

/// Items asked for at once, unless the relay's mailboxes hold few messages:
/// each answer is a message, and they must not push each other out.
const MAX_WANT_BATCH: usize = 64;

/// A batch that hasn't fully arrived is asked for again after this long.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(2 * 60);

/// An item a member never sends, say one that expired there, is dropped
/// after this many requests. If it still differs, the next digest finds it.
const MAX_ASKS: u8 = 3;

/// Ids answered from one request, so a member can't ask for everything at once.
const MAX_ANSWERED: usize = 256;

#[derive(Default)]
pub(crate) struct Reconciling {
    last_digest: Option<Instant>,
    /// What each member has that this device lacks.
    lacking: HashMap<DeviceId, Lacking>,
}

#[derive(Default)]
struct Lacking {
    /// With how often each was asked for.
    entries: HashMap<ItemId, (IdEntry, u8)>,
    /// The last batch, and when it was asked for.
    asked: Vec<ItemId>,
    asked_at: Option<Instant>,
}

impl Lacking {
    /// The next ids to ask for, newest first. `None` while the last batch is
    /// still on its way.
    fn next_batch(&mut self, max: usize) -> Option<Vec<ItemId>> {
        let waiting = self.asked.iter().any(|id| self.entries.contains_key(id));
        if waiting && self.asked_at.is_some_and(|at| at.elapsed() < ASK_AGAIN_AFTER) {
            return None;
        }
        let mut ids: Vec<(u8, ItemId)> = self.entries.iter().map(|(id, (_, asks))| (*asks, *id)).collect();
        // Those asked for least first, so one that never comes doesn't block the rest.
        ids.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let ids: Vec<ItemId> = ids.into_iter().take(max).map(|(_, id)| id).collect();
        for id in &ids {
            if let Some((_, asks)) = self.entries.get_mut(id) {
                *asks += 1;
            }
        }
        self.asked = ids.clone();
        self.asked_at = Some(Instant::now());
        Some(ids)
    }
}

impl Session {
    /// Sends every member a digest of what this device holds, through the
    /// relay. Also sent on its own while syncing, see `send_digests_if_due`.
    pub async fn send_digests(&self) {
        if !self.has_relay() {
            return;
        }
        let sealed = {
            let engine = self.engine.lock().await;
            if engine.is_removed() {
                return;
            }
            engine.seal_for_control_all_members(now_ms(), &LogEntry::Digest(engine.digest(now_ms())))
        };
        self.reconciling.lock().unwrap().last_digest = Some(Instant::now());
        match sealed {
            Ok(sealed) => {
                if let Err(e) = sync::push_control(&self.relay(), sealed).await {
                    log::info!("failed to send a digest: {e}");
                }
            }
            Err(e) => log::warn!("failed to seal a digest: {e}"),
        }
    }

    /// Often enough that a digest reaches a member before the relay drops
    /// the one before.
    async fn digest_interval(&self) -> Duration {
        match self.relay_limits().await {
            Some(limits) => DIGEST_INTERVAL
                .min(limits.mailbox_retention / 3)
                .max(MIN_DIGEST_INTERVAL),
            None => DIGEST_INTERVAL,
        }
    }

    pub(crate) async fn send_digests_if_due(&self) {
        let last = self.reconciling.lock().unwrap().last_digest;
        if let Some(last) = last
            && last.elapsed() < self.digest_interval().await
        {
            return;
        }
        self.send_digests().await;
    }

    /// The periodic part, in the background: a digest if one is due, and
    /// the next request for what this device lacks. One run at a time.
    pub(crate) fn reconcile_soon(self: &Arc<Self>) {
        let session = Arc::clone(self);
        tokio::spawn(async move {
            let Ok(_one_at_a_time) = session.reconcile_run.try_lock() else {
                return;
            };
            session.send_digests_if_due().await;
            session.request_wanted().await;
        });
    }

    /// Answers the members' digests, lists and requests.
    pub(crate) async fn reconcile_inbound(&self, inbox: Vec<(DeviceId, Reconcile)>) {
        if inbox.is_empty() || !self.has_relay() {
            return;
        }
        for (sender, message) in inbox {
            match message {
                Reconcile::Digest(digest) => {
                    {
                        // Locked until the sends are dropped, see `confirm_held`.
                        let engine = self.engine.lock().await;
                        let matching = engine.matching_buckets(now_ms(), &digest);
                        self.confirm_held(sender, |item_id| matching.contains(&bucket_of(item_id)));
                    }
                    let answer =
                        self.engine
                            .lock()
                            .await
                            .answer_digest(now_ms(), sender, &digest, MAX_LISTS, MAX_LIST_ENTRIES);
                    self.send_control_to(sender, answer.control).await;
                    self.send_items_to(sender, answer.names).await;
                }
                Reconcile::IdList(list) => {
                    let (comparison, answer) = {
                        let engine = self.engine.lock().await;
                        let comparison = engine.compare_id_list(now_ms(), &list);
                        let answer = if comparison.has_more && list.answer {
                            engine.id_lists_over(now_ms(), &list, MAX_LIST_ENTRIES)
                        } else {
                            Vec::new()
                        };
                        (comparison, answer)
                    };
                    if !comparison.outdated.is_empty() {
                        // Bounded like a request, so the answers don't push
                        // each other out of the mailbox. Digests bring the rest.
                        let mut outdated = comparison.outdated;
                        outdated.truncate(self.want_batch().await);
                        let ops = self.engine.lock().await.ops_for_items(now_ms(), &outdated);
                        self.send_items_to(sender, ops).await;
                    }
                    if !comparison.wanted.is_empty() {
                        let mut reconciling = self.reconciling.lock().unwrap();
                        let lacking = reconciling.lacking.entry(sender).or_default();
                        for entry in comparison.wanted {
                            lacking
                                .entries
                                .entry(entry.item_id)
                                .and_modify(|(known, _)| *known = entry)
                                .or_insert((entry, 0));
                        }
                    }
                    self.send_control_to(sender, answer.into_iter().map(LogEntry::IdList).collect())
                        .await;
                }
                Reconcile::Wanted(mut item_ids) => {
                    item_ids.truncate(MAX_ANSWERED);
                    let ops = self.engine.lock().await.ops_for_items(now_ms(), &item_ids);
                    self.send_items_to(sender, ops).await;
                }
            }
        }
        self.request_wanted().await;
    }

    /// Asks each member for the next few items this device lacks from it,
    /// once the ones asked for before have arrived.
    pub(crate) async fn request_wanted(&self) {
        if self.reconciling.lock().unwrap().lacking.is_empty() {
            return;
        }
        let batch = self.want_batch().await;
        let requests: Vec<(DeviceId, Vec<ItemId>)> = {
            let engine = self.engine.lock().await;
            let mut reconciling = self.reconciling.lock().unwrap();
            reconciling.lacking.retain(|device_id, lacking| {
                lacking
                    .entries
                    .retain(|_, (entry, asks)| *asks < MAX_ASKS && engine.lacks(entry));
                engine.is_active_member(device_id) && !lacking.entries.is_empty()
            });
            reconciling
                .lacking
                .iter_mut()
                .filter_map(|(device_id, lacking)| Some((*device_id, lacking.next_batch(batch)?)))
                .collect()
        };
        for (device_id, item_ids) in requests {
            self.send_control_to(device_id, vec![LogEntry::ItemsWanted(item_ids)])
                .await;
        }
    }

    /// A quarter of what a mailbox holds, so the answers leave room for
    /// what else arrives meanwhile.
    async fn want_batch(&self) -> usize {
        match self.relay_limits().await {
            Some(limits) => (limits.max_mailbox_messages / 4).clamp(1, MAX_WANT_BATCH as u64) as usize,
            None => MAX_WANT_BATCH,
        }
    }

    /// Over the control channel, which a member on another epoch can open too.
    async fn send_control_to(&self, device_id: DeviceId, entries: Vec<LogEntry>) {
        if entries.is_empty() {
            return;
        }
        let sealed: Vec<_> = {
            let engine = self.engine.lock().await;
            entries
                .iter()
                .filter_map(|entry| Some((device_id, engine.seal_for_control(now_ms(), device_id, entry).ok()?)))
                .collect()
        };
        if let Err(e) = sync::push_control(&self.relay(), sealed).await {
            log::info!("failed to send a reconciliation message: {e}");
        }
    }

    async fn send_items_to(&self, device_id: DeviceId, ops: Vec<ItemOp>) {
        if ops.is_empty() {
            return;
        }
        let sealed: Vec<_> = {
            let engine = self.engine.lock().await;
            ops.into_iter()
                .filter_map(|op| {
                    let (token, envelope) = engine.seal_for(device_id, &LogEntry::Item(op)).ok()?;
                    Some((device_id, token, envelope))
                })
                .collect()
        };
        if let Err(e) = sync::push_sealed(&self.relay(), sealed).await {
            log::info!("failed to send the items a member asked for: {e}");
        }
    }
}
