//! [`Pager::random`]: a small seeded generator in place of Python's `random` module.
//!
//! The numbers differ from pagerctl.py's for the same seed; only the range and the
//! repeatability for a given seed carry over.

use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::backend::Backend;
use crate::pager::Pager;

/// SplitMix64, behind a mutex: 32-bit MIPS has no 64-bit atomics.
#[derive(Debug)]
pub(crate) struct Rng(Mutex<u64>);

impl Default for Rng {
    /// Seeded from the clock, as Python's `random` seeds itself from the OS.
    fn default() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self(Mutex::new(
            now.as_nanos() as u64 ^ u64::from(std::process::id()),
        ))
    }
}

impl Rng {
    fn state(&self) -> MutexGuard<'_, u64> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn seed(&self, seed: u64) {
        *self.state() = seed;
    }

    fn next_u64(&self) -> u64 {
        let mut s = self.state();
        *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`, for `n > 0`, by rejecting the top partial range.
    fn below(&self, n: u64) -> u64 {
        let zone = u64::MAX - u64::MAX % n;
        loop {
            let v = self.next_u64();
            if v < zone {
                return v % n;
            }
        }
    }
}

impl<B: Backend> Pager<B> {
    /// A random number in `0..max`, or 0 when `max` is 0.
    pub fn random(&self, max: u32) -> u32 {
        if max == 0 {
            return 0;
        }
        // Below `max`, so it fits.
        self.rng.below(max.into()) as u32
    }

    /// Restarts [`random`](Self::random)'s sequence from `seed`; the same seed gives the same
    /// sequence.
    pub fn seed_random(&self, seed: u64) {
        self.rng.seed(seed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn below_stays_in_range_and_covers_it() {
        let rng = Rng::default();
        let mut seen = [false; 7];
        for _ in 0..1000 {
            seen[rng.below(7) as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
        assert!((0..100).all(|_| rng.below(1) == 0));
        assert!((0..100).all(|_| rng.below(u64::MAX) < u64::MAX));
    }

    #[test]
    fn same_seed_same_sequence() {
        let (a, b) = (Rng::default(), Rng::default());
        a.seed(42);
        b.seed(42);
        let xs: Vec<u64> = (0..10).map(|_| a.below(1000)).collect();
        let ys: Vec<u64> = (0..10).map(|_| b.below(1000)).collect();
        assert_eq!(xs, ys);
        a.seed(43);
        let zs: Vec<u64> = (0..10).map(|_| a.below(1000)).collect();
        assert_ne!(xs, zs);
    }
}
