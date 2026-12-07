//! Per-token queues of opaque `LOG_PUSH` payloads, in memory and optionally
//! mirrored to disk so they survive a restart.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use stash_schema::{MailboxToken, hex};
use tracing::warn;

struct Entry {
    payload: Vec<u8>,
    enqueued_at: SystemTime,
    /// Orders entries across restarts. Also the entry's file name on disk.
    seq: u64,
}

pub struct MailboxStore {
    queues: HashMap<MailboxToken, VecDeque<Entry>>,
    /// Per-token capacity. The oldest entry is dropped on overflow.
    max_queue_len: usize,
    /// One directory per token, one file per entry. `None` keeps memory only.
    dir: Option<PathBuf>,
    next_seq: u64,
}

impl MailboxStore {
    /// Memory only: a restart drops every mailbox.
    pub fn in_memory(max_queue_len: usize) -> Self {
        Self {
            queues: HashMap::new(),
            max_queue_len,
            dir: None,
            next_seq: 0,
        }
    }

    /// Mirrors every mailbox to `dir` and loads what a previous run left there.
    pub fn persistent(dir: impl Into<PathBuf>, max_queue_len: usize) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        let mut store = Self {
            queues: HashMap::new(),
            max_queue_len,
            dir: Some(dir.clone()),
            next_seq: 0,
        };
        for token_dir in fs::read_dir(&dir)? {
            let token_dir = token_dir?;
            let name = token_dir.file_name().to_string_lossy().into_owned();
            let Some(token) = hex::decode(&name).and_then(|b| MailboxToken::try_from(b).ok()) else {
                continue;
            };
            if !token_dir.file_type()?.is_dir() {
                continue;
            }
            let mut entries = Vec::new();
            for file in fs::read_dir(token_dir.path())? {
                let file = file?;
                match parse_entry_name(&file.file_name().to_string_lossy()) {
                    Some((seq, enqueued_at)) => entries.push(Entry {
                        payload: fs::read(file.path())?,
                        enqueued_at,
                        seq,
                    }),
                    // A write the last run didn't finish.
                    None => remove_file_logged(&file.path()),
                }
            }
            entries.sort_by_key(|e| e.seq);
            // The limit may have been lowered since the last run.
            let excess = entries.len().saturating_sub(max_queue_len);
            for dropped in entries.drain(..excess) {
                remove_file_logged(&entry_path(&dir, &token, &dropped));
            }
            if let Some(last) = entries.last() {
                store.next_seq = store.next_seq.max(last.seq + 1);
                store.queues.insert(token, entries.into());
            }
        }
        Ok(store)
    }

    /// Fails only if the entry can't be written to disk. Nothing is queued then.
    pub fn push(&mut self, token: MailboxToken, payload: Vec<u8>) -> io::Result<()> {
        let entry = Entry {
            payload,
            enqueued_at: SystemTime::now(),
            seq: self.next_seq,
        };
        self.next_seq += 1;
        if let Some(dir) = &self.dir {
            let path = entry_path(dir, &token, &entry);
            let token_dir = path.parent().expect("entry_path always has a parent");
            fs::create_dir_all(token_dir)?;
            // Renamed into place, so a crash never leaves half a message.
            let tmp = token_dir.join(format!("tmp-{:016x}", entry.seq));
            fs::write(&tmp, &entry.payload)?;
            fs::rename(&tmp, &path)?;
        }
        let queue = self.queues.entry(token).or_default();
        while queue.len() >= self.max_queue_len {
            let Some(dropped) = queue.pop_front() else { break };
            if let Some(dir) = &self.dir {
                remove_file_logged(&entry_path(dir, &token, &dropped));
            }
        }
        queue.push_back(entry);
        Ok(())
    }

    /// Drains the queue, oldest first. There is no ack step.
    pub fn pull(&mut self, token: &MailboxToken) -> Vec<Vec<u8>> {
        let Some(queue) = self.queues.remove(token) else {
            return Vec::new();
        };
        if let Some(dir) = &self.dir {
            // If this fails the messages come back after a restart. Devices
            // drop what they have already seen.
            if let Err(e) = fs::remove_dir_all(dir.join(hex::encode(token))) {
                warn!(error = %e, "failed to delete a pulled mailbox from disk");
            }
        }
        queue.into_iter().map(|e| e.payload).collect()
    }

    pub fn sweep_expired(&mut self, ttl: Duration) {
        let now = SystemTime::now();
        let dir = self.dir.as_deref();
        self.queues.retain(|token, queue| {
            queue.retain(|e| {
                // A clock that went backwards reads as age zero.
                let keep = now.duration_since(e.enqueued_at).unwrap_or_default() < ttl;
                if let (false, Some(dir)) = (keep, dir) {
                    remove_file_logged(&entry_path(dir, token, e));
                }
                keep
            });
            if let (true, Some(dir)) = (queue.is_empty(), dir) {
                let _ = fs::remove_dir(dir.join(hex::encode(token)));
            }
            !queue.is_empty()
        });
    }
}

/// `<dir>/<token hex>/<seq hex>-<enqueued, unix ms>`
fn entry_path(dir: &Path, token: &MailboxToken, entry: &Entry) -> PathBuf {
    let millis = entry
        .enqueued_at
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    dir.join(hex::encode(token))
        .join(format!("{:016x}-{millis}", entry.seq))
}

fn parse_entry_name(name: &str) -> Option<(u64, SystemTime)> {
    let (seq, millis) = name.split_once('-')?;
    let seq = u64::from_str_radix(seq, 16).ok()?;
    let enqueued_at = UNIX_EPOCH.checked_add(Duration::from_millis(millis.parse().ok()?))?;
    Some((seq, enqueued_at))
}

fn remove_file_logged(path: &Path) {
    if let Err(e) = fs::remove_file(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        warn!(error = %e, "failed to delete a mailbox message from disk");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: usize = 256;

    #[test]
    fn push_then_pull_drains_in_order() {
        let mut store = MailboxStore::in_memory(MAX);
        let token = [1u8; 32];
        store.push(token, b"first".to_vec()).unwrap();
        store.push(token, b"second".to_vec()).unwrap();

        assert_eq!(store.pull(&token), vec![b"first".to_vec(), b"second".to_vec()]);
        assert!(store.pull(&token).is_empty());
    }

    #[test]
    fn separate_tokens_do_not_see_each_others_mail() {
        let mut store = MailboxStore::in_memory(MAX);
        let a = [1u8; 32];
        let b = [2u8; 32];
        store.push(a, b"for a".to_vec()).unwrap();

        assert!(store.pull(&b).is_empty());
        assert_eq!(store.pull(&a), vec![b"for a".to_vec()]);
    }

    #[test]
    fn queue_overflow_drops_oldest_first() {
        let mut store = MailboxStore::in_memory(MAX);
        let token = [3u8; 32];
        for i in 0..MAX + 10 {
            store.push(token, vec![i as u8]).unwrap();
        }
        let drained = store.pull(&token);
        assert_eq!(drained.len(), MAX);
        assert_eq!(drained.first().unwrap(), &vec![10u8]);
    }

    #[test]
    fn sweep_expired_drops_old_entries_and_empty_queues() {
        let mut store = MailboxStore::in_memory(MAX);
        let token = [4u8; 32];
        store.push(token, b"stale".to_vec()).unwrap();

        std::thread::sleep(Duration::from_millis(20));
        store.sweep_expired(Duration::from_millis(5));

        assert!(store.pull(&token).is_empty());
        assert!(!store.queues.contains_key(&token));
    }

    #[test]
    fn a_persistent_store_keeps_its_mailboxes_in_order_across_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let a = [5u8; 32];
        let b = [6u8; 32];
        {
            let mut store = MailboxStore::persistent(dir.path(), MAX).unwrap();
            for i in 0..20u8 {
                store.push(a, vec![i]).unwrap();
            }
            store.push(b, b"for b".to_vec()).unwrap();
        }

        let mut reopened = MailboxStore::persistent(dir.path(), MAX).unwrap();
        // Pushes after the restart sort behind what was loaded.
        reopened.push(a, vec![20]).unwrap();
        assert_eq!(reopened.pull(&a), (0..=20u8).map(|i| vec![i]).collect::<Vec<_>>());
        assert_eq!(reopened.pull(&b), vec![b"for b".to_vec()]);
    }

    #[test]
    fn a_pulled_mailbox_does_not_come_back_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let token = [7u8; 32];
        {
            let mut store = MailboxStore::persistent(dir.path(), MAX).unwrap();
            store.push(token, b"once".to_vec()).unwrap();
            assert_eq!(store.pull(&token), vec![b"once".to_vec()]);
        }
        let mut reopened = MailboxStore::persistent(dir.path(), MAX).unwrap();
        assert!(reopened.pull(&token).is_empty());
    }

    #[test]
    fn overflow_and_expiry_also_delete_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let token = [8u8; 32];
        {
            let mut store = MailboxStore::persistent(dir.path(), 2).unwrap();
            for i in 0..3u8 {
                store.push(token, vec![i]).unwrap();
            }
        }
        let mut reopened = MailboxStore::persistent(dir.path(), 2).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        reopened.push(token, vec![3]).unwrap();
        reopened.sweep_expired(Duration::from_millis(10));
        drop(reopened);

        let mut reopened = MailboxStore::persistent(dir.path(), 2).unwrap();
        assert_eq!(reopened.pull(&token), vec![vec![3u8]]);
    }

    #[test]
    fn messages_from_before_a_restart_still_expire() {
        let dir = tempfile::tempdir().unwrap();
        let token = [9u8; 32];
        MailboxStore::persistent(dir.path(), MAX)
            .unwrap()
            .push(token, b"old".to_vec())
            .unwrap();
        std::thread::sleep(Duration::from_millis(20));

        let mut reopened = MailboxStore::persistent(dir.path(), MAX).unwrap();
        reopened.sweep_expired(Duration::from_millis(10));
        assert!(reopened.pull(&token).is_empty());
        assert!(!dir.path().join(hex::encode(&token)).exists());
    }

    #[test]
    fn an_unfinished_write_is_cleaned_up_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let token = [10u8; 32];
        MailboxStore::persistent(dir.path(), MAX)
            .unwrap()
            .push(token, b"whole".to_vec())
            .unwrap();
        let leftover = dir.path().join(hex::encode(&token)).join("tmp-00000000000000ff");
        fs::write(&leftover, b"half").unwrap();

        let mut reopened = MailboxStore::persistent(dir.path(), MAX).unwrap();
        assert_eq!(reopened.pull(&token), vec![b"whole".to_vec()]);
        assert!(!leftover.exists());
    }
}
