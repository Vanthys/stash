//! Hybrid Logical Clock packed as `physical_ms:48 | logical:12 | tiebreak:4`.
//! A device with a skewed wall clock can't permanently win or lose LWW
//! conflicts, because `observe` folds in the highest timestamp seen from peers.

const LOGICAL_BITS: u32 = 12;
const TIEBREAK_BITS: u32 = 4;
const LOGICAL_MASK: u64 = (1 << LOGICAL_BITS) - 1;
const TIEBREAK_MASK: u64 = (1 << TIEBREAK_BITS) - 1;
const PHYSICAL_MAX: u64 = (1u64 << 48) - 1;

/// How far ahead of the local wall clock a remote timestamp may pull this clock.
pub const MAX_DRIFT_MS: u64 = 60 * 60 * 1000;

/// Field order makes integer comparison equal lexicographic tuple comparison.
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

/// Breaks ties between devices with identical `(physical_ms, logical)`.
pub fn device_tiebreak(device_id: &[u8; 32]) -> u8 {
    device_id[31] & (TIEBREAK_MASK as u8)
}

/// Holds the highest `(physical, logical)` produced or observed so far.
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

    /// Local event. Correctness does not depend on `now_ms` being accurate or monotonic.
    pub fn next(&mut self, now_ms: u64) -> u64 {
        let now_ms = now_ms.min(PHYSICAL_MAX);
        if now_ms > self.last_physical {
            self.advance_to(now_ms, 0)
        } else {
            self.advance_to(self.last_physical, u64::from(self.last_logical) + 1)
        }
    }

    /// Receive event. Keeps this clock ahead of every timestamp it has seen
    /// within `MAX_DRIFT_MS` of `now_ms`; one further ahead is clamped to that bound.
    pub fn observe(&mut self, now_ms: u64, remote: u64) -> u64 {
        let now_ms = now_ms.min(PHYSICAL_MAX);
        let (remote_physical, remote_logical, _) = unpack(remote);
        let bound = now_ms.saturating_add(MAX_DRIFT_MS).min(PHYSICAL_MAX);
        let (remote_physical, remote_logical) = if remote_physical > bound {
            (bound, 0)
        } else {
            (remote_physical, remote_logical)
        };
        let max_physical = now_ms.max(self.last_physical).max(remote_physical);

        let logical = if max_physical == self.last_physical && max_physical == remote_physical {
            self.last_logical.max(remote_logical)
        } else if max_physical == self.last_physical {
            self.last_logical
        } else if max_physical == remote_physical {
            remote_logical
        } else {
            return self.advance_to(max_physical, 0);
        };
        self.advance_to(max_physical, u64::from(logical) + 1)
    }

    /// Logical has 12 bits. Past that, borrow the next millisecond instead of
    /// wrapping, which would sort before earlier timestamps. At the top of the
    /// 48-bit range the clock stays at its last value.
    fn advance_to(&mut self, physical: u64, logical: u64) -> u64 {
        if logical > LOGICAL_MASK && physical >= PHYSICAL_MAX {
            self.last_physical = PHYSICAL_MAX;
            self.last_logical = LOGICAL_MASK as u16;
        } else if logical > LOGICAL_MASK {
            self.last_physical = physical + 1;
            self.last_logical = 0;
        } else {
            self.last_physical = physical;
            self.last_logical = logical as u16;
        }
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
        let t2 = clock.next(500);
        let t3 = clock.next(500);

        assert!(t2 > t1, "HLC must stay monotonic even when now_ms goes backwards");
        assert!(t3 > t2, "repeated stalled physical time still advances via logical");
    }

    #[test]
    fn logical_overflow_carries_into_physical() {
        let mut clock = HlcClock::new(&[3u8; 32]);
        let mut last = clock.next(1_000);
        for _ in 0..5_000 {
            let ts = clock.next(1_000);
            assert!(ts > last, "a burst within one millisecond must stay monotonic");
            last = ts;
        }
    }

    #[test]
    fn observing_a_remote_at_max_logical_stays_ahead() {
        let mut clock = HlcClock::new(&[4u8; 32]);
        let remote = pack(1_000, LOGICAL_MASK as u16, 0);
        assert!(clock.observe(1_000, remote) > remote);
    }

    #[test]
    fn observing_a_future_remote_timestamp_advances_local_clock() {
        let mut a = HlcClock::new(&[1u8; 32]);
        let mut b = HlcClock::new(&[2u8; 32]);

        let b_ts = b.next(10_000);

        let a_ts = a.observe(1_000, b_ts);
        assert!(
            a_ts > b_ts,
            "A's next timestamp must be strictly after what it observed"
        );

        let a_ts2 = a.next(1_001);
        assert!(a_ts2 > a_ts);
    }

    #[test]
    fn a_remote_past_the_drift_bound_does_not_move_the_clock_past_it() {
        let mut clock = HlcClock::new(&[5u8; 32]);
        let now = 1_000_000;
        let far = pack(now + 100 * MAX_DRIFT_MS, 0, 0);
        let ts = clock.observe(now, far);
        let (physical, _, _) = unpack(ts);
        assert!(physical <= now + MAX_DRIFT_MS);
        assert!(clock.next(now + 1) < far);
    }

    #[test]
    fn a_remote_within_the_drift_bound_is_still_followed() {
        let mut clock = HlcClock::new(&[5u8; 32]);
        let remote = pack(1_000 + MAX_DRIFT_MS, 7, 0);
        assert!(clock.observe(1_000, remote) > remote);
    }

    #[test]
    fn timestamps_stay_monotonic_at_the_top_of_the_range() {
        let mut clock = HlcClock::new(&[6u8; 32]);
        let mut last = clock.next(PHYSICAL_MAX);
        for now in [PHYSICAL_MAX, u64::MAX, PHYSICAL_MAX - 5] {
            for _ in 0..5_000 {
                let ts = clock.next(now);
                assert!(ts >= last);
                last = ts;
            }
        }
        assert!(clock.observe(u64::MAX, u64::MAX) >= last);
        assert_eq!(unpack(last).0, PHYSICAL_MAX);
    }
}
