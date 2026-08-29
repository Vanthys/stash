//! Ephemeral ring-buffer queue keyed by blind `mailbox_token`. Holds opaque
//! `LOG_PUSH` payloads until pulled or expired — never authoritative for
//! group membership or catalog state, and never parses what it stores (the
//! bytes are, in the real system, an encrypted `WireEnvelope`; this relay
//! doesn't need to know that to do its job).

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use stash_schema::MailboxToken;

/// Per-token queue capacity. Past this, the oldest entry is dropped to make
/// room — a relay is a mailbox, not a durable queue (technical.md section 8:
/// "bounded infrastructure cost").
const MAX_QUEUE_LEN: usize = 256;

struct Entry {
    payload: Vec<u8>,
    enqueued_at: Instant,
}

#[derive(Default)]
pub struct MailboxStore {
    queues: HashMap<MailboxToken, VecDeque<Entry>>,
}

impl MailboxStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueues `payload` for `token`, evicting the oldest entry first if the
    /// queue is already at capacity.
    pub fn push(&mut self, token: MailboxToken, payload: Vec<u8>) {
        let queue = self.queues.entry(token).or_default();
        if queue.len() >= MAX_QUEUE_LEN {
            queue.pop_front();
        }
        queue.push_back(Entry {
            payload,
            enqueued_at: Instant::now(),
        });
    }

    /// Drains and returns everything currently queued for `token`, oldest
    /// first (pull-and-clear — there's no separate ack step for mailbox
    /// messages, unlike blobs; see technical.md section 7).
    pub fn pull(&mut self, token: &MailboxToken) -> Vec<Vec<u8>> {
        match self.queues.remove(token) {
            Some(queue) => queue.into_iter().map(|e| e.payload).collect(),
            None => Vec::new(),
        }
    }

    /// Drops entries older than `ttl` across all queues, and drops any queue
    /// left empty afterward. The relay "only holds recent sync queues"
    /// (technical.md section 8) — this is what enforces that.
    pub fn sweep_expired(&mut self, ttl: Duration) {
        let now = Instant::now();
        self.queues.retain(|_, queue| {
            queue.retain(|e| now.duration_since(e.enqueued_at) < ttl);
            !queue.is_empty()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_then_pull_drains_in_order() {
        let mut store = MailboxStore::new();
        let token = [1u8; 32];
        store.push(token, b"first".to_vec());
        store.push(token, b"second".to_vec());

        assert_eq!(store.pull(&token), vec![b"first".to_vec(), b"second".to_vec()]);
        // pull drains — a second pull sees nothing.
        assert!(store.pull(&token).is_empty());
    }

    #[test]
    fn separate_tokens_do_not_see_each_others_mail() {
        let mut store = MailboxStore::new();
        let a = [1u8; 32];
        let b = [2u8; 32];
        store.push(a, b"for a".to_vec());

        assert!(store.pull(&b).is_empty());
        assert_eq!(store.pull(&a), vec![b"for a".to_vec()]);
    }

    #[test]
    fn queue_overflow_drops_oldest_first() {
        let mut store = MailboxStore::new();
        let token = [3u8; 32];
        for i in 0..MAX_QUEUE_LEN + 10 {
            store.push(token, vec![i as u8]);
        }
        let drained = store.pull(&token);
        assert_eq!(drained.len(), MAX_QUEUE_LEN);
        // the first 10 pushed (0..10) should have been evicted
        assert_eq!(drained.first().unwrap(), &vec![10u8]);
    }

    #[test]
    fn sweep_expired_drops_old_entries_and_empty_queues() {
        let mut store = MailboxStore::new();
        let token = [4u8; 32];
        store.push(token, b"stale".to_vec());

        std::thread::sleep(Duration::from_millis(20));
        store.sweep_expired(Duration::from_millis(5));

        assert!(store.pull(&token).is_empty());
        assert!(!store.queues.contains_key(&token));
    }
}
