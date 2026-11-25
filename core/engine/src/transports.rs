//! Which transports each member uses.

use stash_schema::{DeviceId, RelayUse, Transports};

use crate::Engine;

impl Engine {
    /// What `device_id` last announced. `None` if it never did, say on an older version.
    pub fn member_transports(&self, device_id: &DeviceId) -> Option<Transports> {
        self.transports.get(device_id).copied()
    }

    pub fn take_transports_changes(&mut self) -> Vec<DeviceId> {
        std::mem::take(&mut self.transports_changes)
    }

    /// This device's transports to announce. A change is stamped after any
    /// announced before, even if the clock went back since: members keep the
    /// newest. Unchanged, it keeps its stamp.
    pub fn stamp_own_transports(&mut self, lan: bool, relay: RelayUse, now_ms: u64) -> Transports {
        let own = self.device_id();
        let last = self.transports.get(&own).copied();
        if let Some(last) = last.filter(|last| (last.lan, last.relay) == (lan, relay)) {
            return last;
        }
        let last = last.map_or(0, |t| t.updated_ms);
        let transports = Transports {
            lan,
            relay,
            updated_ms: now_ms.max(last + 1),
        };
        self.transports.insert(own, transports);
        if let Some(store) = &self.transports_store
            && let Err(e) = store.save(&own, &transports)
        {
            log::error!("failed to persist this device's transports: {e}");
        }
        transports
    }

    pub(crate) fn apply_transports(&mut self, sender_id: DeviceId, transports: Transports) {
        // Late, from a device removed since: nothing to answer or hold for it.
        if !self.is_active_member(&sender_id) {
            return;
        }
        let newer = self
            .transports
            .get(&sender_id)
            .is_none_or(|known| transports.updated_ms > known.updated_ms);
        if !newer {
            return;
        }
        let changed = self
            .transports
            .insert(sender_id, transports)
            .is_none_or(|known| (known.lan, known.relay) != (transports.lan, transports.relay));
        if changed {
            self.transports_changes.push(sender_id);
        }
        if let Some(store) = &self.transports_store
            && let Err(e) = store.save(&sender_id, &transports)
        {
            log::error!("failed to persist a member's transports: {e}");
        }
    }
}
