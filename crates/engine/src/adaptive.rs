//! Per-worker adaptive HTTP Range request sizing (4 MiB .. 64 MiB) with slow-start doubling
//! and consecutive-slow-chunk decay, keeping HTTP/1.1 connections reusable across splits.
use std::time::Duration;

pub(crate) const MIN_REQUEST: u64 = 4 * 1024 * 1024; // 4 MiB
pub(crate) const MAX_REQUEST: u64 = 64 * 1024 * 1024; // 64 MiB
const TARGET_SECS: f64 = 2.0;
const SPEED_RISING: f64 = 1.1;
const SLOW_DECAY_SECS: f64 = 8.0;
const SLOW_STREAK_LIMIT: u8 = 2;
const TAIL_STUB_MIN: u64 = 2 * 1024 * 1024; // 2 MiB

#[derive(Debug, Clone)]
pub(crate) struct AdaptiveSizer {
    size: u64,
    last_speed: f64,
    slow_streak: u8,
    disabled: bool,
    seen_keep_alive: bool,
    close_streak: u8,
}

impl AdaptiveSizer {
    pub(crate) fn new() -> Self {
        Self {
            size: MIN_REQUEST,
            last_speed: 0.0,
            slow_streak: 0,
            disabled: false,
            seen_keep_alive: false,
            close_streak: 0,
        }
    }

    /// Disable adaptive chunking for this worker after a 429/503 throttle.
    pub(crate) fn disable(&mut self) {
        self.disabled = true;
    }

    /// Track HTTP/1.x `Connection: close` responses: disable immediately when the first response
    /// closes the connection, or after two consecutive closes once keep-alive was observed.
    pub(crate) fn note_connection(&mut self, closes: bool) {
        if closes {
            self.close_streak = self.close_streak.saturating_add(1);
            if !self.seen_keep_alive || self.close_streak >= 2 {
                self.disabled = true;
            }
        } else {
            self.seen_keep_alive = true;
            self.close_streak = 0;
        }
    }

    /// Compute the exclusive upper bound for the next HTTP Range request
    pub(crate) fn bound(&self, from: u64, seg_end: u64, overlap: u64, min_split: u64) -> u64 {
        if self.disabled || from >= seg_end {
            return seg_end;
        }
        // Guarantee forward progress past verify_overlap on resumed/taken-over segments
        let floor = overlap.saturating_add(min_split.max(64 * 1024));
        let cap = self.size.max(floor);
        let to = seg_end.min(from.saturating_sub(overlap).saturating_add(cap));

        // Avoid leaving a tiny tail stub that would cost an extra round trip.
        if seg_end.saturating_sub(to) < TAIL_STUB_MIN {
            seg_end
        } else {
            to
        }
    }

    /// Update the next bounded request size from the completed chunk's throughput.
    pub(crate) fn on_chunk_done(&mut self, bytes: u64, elapsed: Duration) {
        let secs = elapsed.as_secs_f64();
        if self.disabled || secs <= 0.0 || bytes == 0 {
            return;
        }

        let speed = bytes as f64 / secs;
        if secs > SLOW_DECAY_SECS {
            self.slow_streak = self.slow_streak.saturating_add(1);
            if self.slow_streak >= SLOW_STREAK_LIMIT {
                self.size = (self.size / 2).max(MIN_REQUEST);
                self.slow_streak = 0;
            }
            self.last_speed = speed;
            return;
        }

        self.slow_streak = 0;
        let target = (speed * TARGET_SECS) as u64;
        let grown = if speed > self.last_speed * SPEED_RISING {
            self.size.saturating_mul(2)
        } else {
            self.size
        };

        self.size = target.max(grown).clamp(MIN_REQUEST, MAX_REQUEST);
        self.last_speed = speed;
    }

    /// Reset to the minimum request size after a transport error or reconnect.
    pub(crate) fn on_failure(&mut self) {
        self.size = MIN_REQUEST;
        self.last_speed = 0.0;
        self.slow_streak = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_on_slow_start_rising_speed() {
        let mut s = AdaptiveSizer::new();
        assert_eq!(s.size, MIN_REQUEST);
        s.on_chunk_done(4 * 1024 * 1024, Duration::from_secs(3));
        assert_eq!(s.size, 8 * 1024 * 1024);
        s.on_chunk_done(8 * 1024 * 1024, Duration::from_secs(4));
        assert_eq!(s.size, 16 * 1024 * 1024);
    }

    #[test]
    fn decays_only_after_consecutive_slow_chunks() {
        let mut s = AdaptiveSizer::new();
        s.size = 32 * 1024 * 1024;
        s.on_chunk_done(32 * 1024 * 1024, Duration::from_secs(10));
        assert_eq!(s.size, 32 * 1024 * 1024, "single slow chunk must not decay");
        s.on_chunk_done(32 * 1024 * 1024, Duration::from_secs(10));
        assert_eq!(
            s.size,
            16 * 1024 * 1024,
            "second consecutive slow chunk halves size"
        );

        // A normal chunk resets the slow streak.
        s.on_chunk_done(16 * 1024 * 1024, Duration::from_secs(2));
        assert_eq!(s.size, 32 * 1024 * 1024);
        s.on_chunk_done(32 * 1024 * 1024, Duration::from_secs(10));
        assert_eq!(s.size, 32 * 1024 * 1024);
    }

    #[test]
    fn merges_tiny_tail_stub_and_respects_overlap() {
        let s = AdaptiveSizer::new();
        // 5 MiB left leaves a 1 MiB tail (< TAIL_STUB_MIN), so absorb up to seg_end.
        assert_eq!(s.bound(0, 5 * 1024 * 1024, 0, 12 * 1024), 5 * 1024 * 1024);
        // 20 MiB left splits cleanly at MIN_REQUEST (4 MiB).
        assert_eq!(s.bound(0, 20 * 1024 * 1024, 0, 12 * 1024), 4 * 1024 * 1024);
        // When overlap exceeds MIN_REQUEST, bound must not stop short of the overlap floor.
        let to = s.bound(0, 20 * 1024 * 1024, 5 * 1024 * 1024, 12 * 1024);
        assert!(
            (5 * 1024 * 1024..20 * 1024 * 1024).contains(&to),
            "got {to}"
        );
    }

    #[test]
    fn clamps_max_resets_on_failure_and_stops_when_disabled() {
        let mut s = AdaptiveSizer::new();
        s.on_chunk_done(100 * 1024 * 1024, Duration::from_secs(1));
        assert_eq!(s.size, MAX_REQUEST);

        s.on_failure();
        assert_eq!(s.size, MIN_REQUEST);
        assert_eq!(s.bound(0, 20 * 1024 * 1024, 0, 12 * 1024), MIN_REQUEST);

        s.disable();
        assert_eq!(s.bound(0, 20 * 1024 * 1024, 0, 12 * 1024), 20 * 1024 * 1024);
        s.on_chunk_done(4 * 1024 * 1024, Duration::from_secs(1));
        assert_eq!(s.bound(0, 20 * 1024 * 1024, 0, 12 * 1024), 20 * 1024 * 1024);
    }

    #[test]
    fn connection_close_disables_immediately_or_after_two_consecutive_closes() {
        // Immediate close before any keep-alive disables adaptive sizing on the first response.
        let mut s = AdaptiveSizer::new();
        s.note_connection(true);
        assert_eq!(s.bound(0, 20 * 1024 * 1024, 0, 12 * 1024), 20 * 1024 * 1024);

        // Once keep-alive is seen, a single periodic close does not disable it.
        let mut s = AdaptiveSizer::new();
        s.note_connection(false);
        s.note_connection(true);
        assert_eq!(s.bound(0, 20 * 1024 * 1024, 0, 12 * 1024), MIN_REQUEST);
        // A following keep-alive resets the streak.
        s.note_connection(false);
        s.note_connection(true);
        assert_eq!(s.bound(0, 20 * 1024 * 1024, 0, 12 * 1024), MIN_REQUEST);
        // Two consecutive closes disable adaptive sizing.
        s.note_connection(true);
        assert_eq!(s.bound(0, 20 * 1024 * 1024, 0, 12 * 1024), 20 * 1024 * 1024);
    }
}
