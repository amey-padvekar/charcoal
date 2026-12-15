//! Fixed simulation tick, decoupled from the render frame rate.

use std::time::Duration;

const NANOS_PER_SEC: u64 = 1_000_000_000;

/// Turns variable frame times into a whole number of fixed ticks.
///
/// The accumulator is integer nanoseconds scaled by the tick rate, so
/// 60 Hz is exact: no rounding drift from 16.67 ms.
#[derive(Debug, Clone)]
pub struct FixedClock {
    hz: u64,
    max_frame: Duration,
    /// Elapsed time in units of 1 / (hz * 1e9) seconds.
    acc: u64,
    tick: u64,
}

impl FixedClock {
    /// `hz` ticks per second; frame deltas above `max_frame` are clamped.
    pub fn new(hz: u32, max_frame: Duration) -> Self {
        assert!(hz > 0, "tick rate must be positive");
        Self {
            hz: u64::from(hz),
            max_frame,
            acc: 0,
            tick: 0,
        }
    }

    /// The defaults from ARCHITECTURE.md §7.1: 60 Hz, 250 ms clamp.
    pub fn default_60hz() -> Self {
        Self::new(60, Duration::from_millis(250))
    }

    /// Adds one frame's elapsed time and returns how many ticks to run now.
    pub fn advance(&mut self, frame: Duration) -> u32 {
        let nanos = frame.min(self.max_frame).as_nanos() as u64;
        self.acc += nanos * self.hz;
        let ticks = self.acc / NANOS_PER_SEC;
        self.acc %= NANOS_PER_SEC;
        self.tick += ticks;
        ticks as u32
    }

    /// Fraction of the way to the next tick, in [0, 1), for render interpolation.
    pub fn alpha(&self) -> f32 {
        self.acc as f32 / NANOS_PER_SEC as f32
    }

    /// Ticks run since creation.
    pub fn tick(&self) -> u64 {
        self.tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_second_is_exactly_sixty_ticks() {
        let mut clock = FixedClock::default_60hz();
        let mut ticks = 0;
        // 1000 uneven frames of 1 ms: rounding must not drift.
        for _ in 0..1000 {
            ticks += clock.advance(Duration::from_millis(1));
        }
        assert_eq!(ticks, 60);
        assert_eq!(clock.tick(), 60);
        assert_eq!(clock.alpha(), 0.0);
    }

    #[test]
    fn long_frames_are_clamped() {
        let mut clock = FixedClock::default_60hz();
        // A 5 s debugger pause runs 250 ms worth of ticks, not 300.
        assert_eq!(clock.advance(Duration::from_secs(5)), 15);
    }

    #[test]
    fn alpha_tracks_partial_tick() {
        let mut clock = FixedClock::new(10, Duration::from_secs(1));
        assert_eq!(clock.advance(Duration::from_millis(150)), 1);
        assert!((clock.alpha() - 0.5).abs() < 1e-6);
    }
}
