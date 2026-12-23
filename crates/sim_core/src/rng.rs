use crate::fixed::Fx;

/// Fast, deterministic SplitMix64 PRNG for simulation randomness.
#[derive(Clone, Debug)]
pub struct SimRng {
    state: u64,
}

impl SimRng {
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Deterministic uniform integer in `[0, bound)`.
    #[inline]
    pub fn range_u64(&mut self, bound: u64) -> u64 {
        debug_assert!(bound > 0);
        self.next_u64() % bound
    }

    /// Deterministic fixed-point number in `[min, max)`.
    #[inline]
    pub fn range_fx(&mut self, min: Fx, max: Fx) -> Fx {
        let span = (max.0 - min.0) as u64;
        if span == 0 {
            return min;
        }
        Fx::from_raw(min.0 + (self.next_u64() % span) as i64)
    }
}
