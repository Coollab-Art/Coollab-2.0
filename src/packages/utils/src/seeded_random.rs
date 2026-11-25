/// Pseudo-random numbers that a seed decides, the same on every platform
/// (splitmix64): for tests, and statistics that must give the same result
/// twice. Never for anything secret.
#[derive(Clone, Debug)]
pub struct SeededRandom(u64);

impl SeededRandom {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// `None` for a `bound` of 0, which nothing is below.
    pub fn below(&mut self, bound: usize) -> Option<usize> {
        let below = self.next_u64().checked_rem(bound as u64)?;
        Some(below as usize)
    }

    /// `None` when there is no choice.
    pub fn pick<T: Copy>(&mut self, choices: &[T]) -> Option<T> {
        choices.get(self.below(choices.len())?).copied()
    }

    /// True `percent` times in a hundred.
    pub fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference splitmix64 sequence of the seed 0: a test pinning
    /// numbers drawn from it stays true on every platform and release.
    #[test]
    fn the_seed_0_gives_the_reference_splitmix64_sequence() {
        let mut random = SeededRandom::new(0);
        assert_eq!(
            [random.next_u64(), random.next_u64(), random.next_u64()],
            [
                0xe220_a839_7b1d_cdaf,
                0x6e78_9e6a_a1b9_65f4,
                0x06c4_5d18_8009_454f
            ]
        );
    }
}
