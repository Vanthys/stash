//! Hybrid Logical Clock: packs `physical_ms:48 | logical:12 |
//! device_tiebreak:4` into the `HlcTimestamp` (`u64`) used for
//! `StashItem::modified_at`. Fixes the clock-skew hazard noted in
//! technical.md section 5 — a device with a wrong wall clock can no longer
//! silently and permanently win or lose every future LWW conflict, because
//! `logical` only ever moves forward, and `update()` folds in whatever the
//! highest timestamp this device has *observed* (locally or from a peer) was,
//! not just its own physical clock.

const LOGICAL_BITS: u32 = 12;
const TIEBREAK_BITS: u32 = 4;
const LOGICAL_MASK: u64 = (1 << LOGICAL_BITS) - 1;
const TIEBREAK_MASK: u64 = (1 << TIEBREAK_BITS) - 1;
const PHYSICAL_MAX: u64 = (1u64 << 48) - 1;

/// Packs the three fields into a single `u64`. Field ordering (physical in
/// the high bits, then logical, then tiebreak) makes plain integer comparison
/// on the packed value exactly the lexicographic comparison technical.md
/// section 5 calls for.
pub fn pack(physical_ms: u64, logical: u16, device_tiebreak: u8) -> u64 {
    debug_assert!(physical_ms <= PHYSICAL_MAX, "physical_ms overflows 48 bits");
    let physical = physical_ms.min(PHYSICAL_MAX);
    let logical = (logical as u64) & LOGICAL_MASK;
    let tiebreak = (device_tiebreak as u64) & TIEBREAK_MASK;
    (physical << (LOGICAL_BITS + TIEBREAK_BITS)) | (logical << TIEBREAK_BITS) | tiebreak
}

pub fn unpack(hlc: u64) -> (u64, u16, u8) {
    let tiebreak = (hlc & TIEBREAK_MASK) as u8;
    let logical = ((hlc >> TIEBREAK_BITS) & LOGICAL_MASK) as u16;
    let physical = hlc >> (LOGICAL_BITS + TIEBREAK_BITS);
    (physical, logical, tiebreak)
}

/// Derives a 4-bit device tiebreak from a device id — only used to break ties
/// between two devices that land on the exact same `(physical_ms, logical)`,
/// which given millisecond-resolution physical time and a per-device logical
/// counter should be vanishingly rare.
pub fn device_tiebreak(device_id: &[u8; 32]) -> u8 {
    device_id[31] & (TIEBREAK_MASK as u8)
}

/// Per-device HLC generator. Holds the highest `(physical, logical)` this
/// device has produced or observed so far.
pub struct HlcClock {
    device_tiebreak: u8,
    last_physical: u64,
    last_logical: u16,
}

impl HlcClock {
    pub fn new(device_id: &[u8; 32]) -> Self {
        Self {
            device_tiebreak: device_tiebreak(device_id),
            last_physical: 0,
            last_logical: 0,
        }
    }

    /// HLC "send/local event": advance the clock for a mutation this device
    /// is making right now. `now_ms` is a wall-clock read — used only to keep
    /// `physical_ms` roughly tracking real time for humans; correctness does
    /// not depend on it being accurate or monotonic.
    pub fn next(&mut self, now_ms: u64) -> u64 {
        if now_ms > self.last_physical {
            self.last_physical = now_ms;
            self.last_logical = 0;
        } else {
            self.last_logical = self.last_logical.saturating_add(1);
        }
        pack(self.last_physical, self.last_logical, self.device_tiebreak)
    }

    /// HLC "receive event": fold in a timestamp observed from a remote item
    /// (or any other peer-originated HLC) so this device's clock never falls
    /// behind anything it has seen — this is what actually gives HLC its
    /// monotonicity guarantee across devices, not just within one.
    pub fn observe(&mut self, now_ms: u64, remote: u64) -> u64 {
        let (remote_physical, remote_logical, _) = unpack(remote);
        let max_physical = now_ms.max(self.last_physical).max(remote_physical);

        self.last_logical = if max_physical == self.last_physical && max_physical == remote_physical {
            self.last_logical.max(remote_logical).saturating_add(1)
        } else if max_physical == self.last_physical {
            self.last_logical.saturating_add(1)
        } else if max_physical == remote_physical {
            remote_logical.saturating_add(1)
        } else {
            0
        };
        self.last_physical = max_physical;
        pack(self.last_physical, self.last_logical, self.device_tiebreak)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_unpack_roundtrip() {
        let hlc = pack(1_700_000_000_000, 42, 7);
        assert_eq!(unpack(hlc), (1_700_000_000_000, 42, 7));
    }

    #[test]
    fn ordering_is_lexicographic_on_the_packed_tuple() {
        let earlier = pack(100, 4095, 15);
        let later = pack(101, 0, 0);
        assert!(earlier < later, "physical_ms dominates logical/tiebreak");

        let same_physical_lower_logical = pack(100, 5, 15);
        let same_physical_higher_logical = pack(100, 6, 0);
        assert!(same_physical_lower_logical < same_physical_higher_logical);
    }

    #[test]
    fn clock_skew_does_not_go_backwards() {
        let device_id = [9u8; 32];
        let mut clock = HlcClock::new(&device_id);

        let t1 = clock.next(1_000);
        // The device's wall clock jumps backwards (bad RTC, timezone bug, ...).
        let t2 = clock.next(500);
        let t3 = clock.next(500);

        assert!(t2 > t1, "HLC must stay monotonic even when now_ms goes backwards");
        assert!(t3 > t2, "repeated stalled physical time still advances via logical");
    }

    #[test]
    fn observing_a_future_remote_timestamp_advances_local_clock() {
        let mut a = HlcClock::new(&[1u8; 32]);
        let mut b = HlcClock::new(&[2u8; 32]);

        // B is "ahead" (e.g. its wall clock is fast).
        let b_ts = b.next(10_000);

        // A, running a real-time wall clock, observes B's item.
        let a_ts = a.observe(1_000, b_ts);
        assert!(a_ts > b_ts, "A's next timestamp must be strictly after what it observed");

        // A's subsequent local events stay ahead of what it observed too.
        let a_ts2 = a.next(1_001);
        assert!(a_ts2 > a_ts);
    }
}
