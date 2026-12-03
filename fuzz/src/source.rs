//! The bytes every generator decision is read from.
//!
//! A case is a function of its bytes alone, so a seed replays it, a reducer
//! shrinks it by editing bytes, and a coverage-guided fuzzer can drive it.
//! An exhausted source answers 0 to everything, and each generator puts its
//! smallest alternative first, so every case terminates.

pub struct Source<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Source<'a> {
    pub fn new(data: &'a [u8]) -> Source<'a> {
        Source { data, pos: 0 }
    }

    pub fn exhausted(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn byte(&mut self) -> u8 {
        let b = self.data.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        b
    }

    /// A value in `0..n`; 0 when `n` is 0.
    pub fn below(&mut self, n: usize) -> usize {
        match n {
            0 | 1 => 0,
            n if n <= 256 => self.byte() as usize % n,
            n => (((self.byte() as usize) << 8) | self.byte() as usize) % n,
        }
    }

    /// True `n` times in 256, and never on an exhausted source.
    pub fn chance(&mut self, n: u8) -> bool {
        self.byte() as usize + n as usize >= 256
    }

    pub fn flip(&mut self) -> bool {
        self.chance(128)
    }

    pub fn pick<'t, T>(&mut self, xs: &'t [T]) -> &'t T {
        &xs[self.below(xs.len())]
    }

    /// A length in `0..=max`, short more often than long.
    pub fn count(&mut self, max: usize) -> usize {
        let b = self.byte() as usize;
        if b < 96 { 0 } else { 1 + (b - 96) % max.max(1) }.min(max)
    }

    pub fn i64(&mut self) -> i64 {
        match self.below(8) {
            0 => 0,
            1 => 1,
            2 => -1,
            3 => i64::MAX,
            4 => i64::MIN,
            5 => self.byte() as i64,
            6 => -(self.byte() as i64),
            _ => {
                let mut v = 0u64;
                for _ in 0..8 {
                    v = (v << 8) | self.byte() as u64;
                }
                v as i64
            }
        }
    }
}

/// The bytes of seed `seed`: a splitmix64 stream, whose length varies with
/// the seed so that small and large cases both come up.
pub fn seed_bytes(seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1);
    let mut next = move || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let len = match next() % 4 {
        0 => 32,
        1 => 256,
        2 => 1024,
        _ => 4096,
    };
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        out.extend_from_slice(&next().to_le_bytes());
    }
    out.truncate(len);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausted_source_answers_zero() {
        let mut s = Source::new(&[]);
        assert!(s.exhausted());
        assert_eq!(s.below(7), 0);
        assert_eq!(s.count(5), 0);
        assert!(!s.flip());
        assert_eq!(s.i64(), 0);
    }

    #[test]
    fn seeds_are_deterministic_and_distinct() {
        assert_eq!(seed_bytes(7), seed_bytes(7));
        assert_ne!(seed_bytes(7), seed_bytes(8));
    }

    #[test]
    fn count_stays_in_range() {
        let bytes: Vec<u8> = (0..=255).collect();
        let mut s = Source::new(&bytes);
        for _ in 0..256 {
            assert!(s.count(3) <= 3);
        }
    }
}
