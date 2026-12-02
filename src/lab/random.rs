//! A small, seeded random number generator for the Monte Carlo simulations.
//!
//! SplitMix64 (Steele, Lea & Flood, 2014): one 64-bit integer of state,
//! advanced by a constant and scrambled with two multiply-xorshift rounds.
//! In C it is the same ten lines with `uint64_t`; here the wrapping
//! arithmetic is explicit (`wrapping_add`, `wrapping_mul`) because Rust
//! treats an accidental overflow as a bug.
//!
//! It is not for cryptography, but it is fast, passes the standard
//! statistical test suites, and the same seed always gives the same
//! numbers, so every published result can be reproduced exactly.

/// The generator. `Clone` on purpose: copying it copies the stream.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> SplitMix64 {
        SplitMix64 { state: seed }
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A uniform number in [0, 1): the top 53 bits, the precision of an `f64`.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A uniform integer in `0..n` (`n` > 0). Multiplying by `n` and keeping
    /// the high 64 bits avoids the slow `%` and its bias towards small numbers.
    pub fn below(&mut self, n: usize) -> usize {
        ((u128::from(self.next_u64()) * n as u128) >> 64) as usize
    }
}

/// A seed from text (e.g. "sp500/200-day filter"), so each simulation has
/// its own stable stream. FNV-1a: xor each byte, multiply by a prime.
pub fn seed_from(text: &str) -> u64 {
    text.bytes().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// The seed of scenario `index` of a simulation: every scenario gets its
/// own stream, so the results do not depend on how scenarios are split
/// among threads.
pub fn scenario_seed(base: u64, index: usize) -> u64 {
    SplitMix64::new(base ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)).next_u64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_reference_sequence() {
        // Reference values of SplitMix64 from seed 0 (and 12345).
        let mut rng = SplitMix64::new(0);
        assert_eq!(rng.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(rng.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(rng.next_u64(), 0x06C4_5D18_8009_454F);
        assert_eq!(SplitMix64::new(12345).next_u64(), 0x2211_8258_A9D1_11A0);
    }

    #[test]
    fn uniform_numbers_look_uniform() {
        let mut rng = SplitMix64::new(42);
        let n = 100_000;
        let values: Vec<f64> = (0..n).map(|_| rng.next_f64()).collect();
        assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
        let mean = values.iter().sum::<f64>() / n as f64;
        assert!((mean - 0.5).abs() < 0.01, "{mean}");
        // Ten buckets of `below(10)`, each close to 10%.
        let mut counts = [0usize; 10];
        for _ in 0..n {
            counts[rng.below(10)] += 1;
        }
        assert!(
            counts.iter().all(|&c| (9_000..11_000).contains(&c)),
            "{counts:?}"
        );
    }

    #[test]
    fn seeds_are_stable_and_distinct() {
        assert_eq!(seed_from("sp500"), seed_from("sp500"));
        assert_ne!(seed_from("sp500"), seed_from("sp501"));
        assert_ne!(scenario_seed(1, 0), scenario_seed(1, 1));
        assert_eq!(scenario_seed(7, 3), scenario_seed(7, 3));
    }
}
