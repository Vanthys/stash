//! Ephemeral per-token queues of opaque `LOG_PUSH` payloads.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use stash_schema::MailboxToken;

/// Per-token capacity. The oldest entry is dropped on overflow.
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

    /// Drains the queue, oldest first. There is no ack step.
    pub fn pull(&mut self, token: &MailboxToken) -> Vec<Vec<u8>> {
        match self.queues.remove(token) {
            Some(queue) => queue.into_iter().map(|e| e.payload).collect(),
            None => Vec::new(),
        }
    }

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
