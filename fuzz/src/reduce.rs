//! Shrinks a failing case by editing its bytes.
//!
//! An exhausted [`crate::Source`] answers 0, and 0 is every generator's
//! smallest alternative, so a shorter or zeroed input is a smaller case.

/// The most candidates tried.
const BUDGET: usize = 4000;

/// A smaller input that still `fails`, by dropping the tail, then chunks,
/// then zeroing bytes, until nothing more goes.
pub fn reduce(bytes: &[u8], fails: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let mut best = bytes.to_vec();
    let mut tries = 0;
    let mut attempt = |candidate: Vec<u8>, best: &mut Vec<u8>| {
        if tries >= BUDGET || candidate == *best {
            return false;
        }
        tries += 1;
        let ok = fails(&candidate);
        if ok {
            *best = candidate;
        }
        ok
    };
    loop {
        let before = best.clone();
        let mut keep = best.len() / 2;
        while keep < best.len() {
            if !attempt(best[..keep].to_vec(), &mut best) {
                keep += (best.len() - keep).div_ceil(2);
            } else {
                keep = best.len() / 2;
            }
        }
        let mut chunk = (best.len() / 2).max(1);
        loop {
            let mut at = 0;
            while at + chunk <= best.len() {
                let mut candidate = best[..at].to_vec();
                candidate.extend_from_slice(&best[at + chunk..]);
                if !attempt(candidate, &mut best) {
                    at += chunk;
                }
            }
            if chunk == 1 {
                break;
            }
            chunk /= 2;
        }
        for at in 0..best.len() {
            if best[at] != 0 {
                let mut candidate = best.clone();
                candidate[at] = 0;
                attempt(candidate, &mut best);
            }
        }
        if best == before {
            return best;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_what_fails() {
        let bytes: Vec<u8> = (0..200).map(|i| (i % 251) as u8 + 1).collect();
        let small = reduce(&bytes, |b| b.contains(&7) && b.contains(&150));
        assert_eq!(small, vec![7, 150]);
    }

    #[test]
    fn zeroes_what_it_cannot_drop() {
        let small = reduce(&[9, 9, 5, 9], |b| b.len() >= 3 && b[2] == 5);
        assert_eq!(small, vec![0, 0, 5]);
    }
}
