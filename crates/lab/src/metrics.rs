//! Nearest-rank percentiles with raw microsecond observations for reproducibility.

use serde::Serialize;

#[derive(Serialize)]
pub struct Distribution {
    samples: Vec<u64>,
    p50: Option<u64>,
    p95: Option<u64>,
    p99: Option<u64>,
    max: Option<u64>,
}

impl Distribution {
    pub fn report(samples: Vec<u64>) -> Self {
        let mut sorted = samples.clone();
        sorted.sort_unstable();
        let rank = |percent: usize| {
            sorted
                .get((sorted.len() * percent).div_ceil(100).saturating_sub(1))
                .copied()
        };
        Self {
            samples,
            p50: rank(50),
            p95: if sorted.len() >= 20 { rank(95) } else { None },
            p99: if sorted.len() >= 100 { rank(99) } else { None },
            max: sorted.last().copied(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_preserves_tails() {
        let values = Distribution::report((1..=100).rev().collect());
        assert_eq!(values.p50, Some(50));
        assert_eq!(values.p95, Some(95));
        assert_eq!(values.p99, Some(99));
        assert_eq!(Distribution::report(Vec::new()).p99, None);
        let small = Distribution::report(vec![1, 3]);
        assert_eq!(small.p95, None);
        assert_eq!(small.max, Some(3));
    }
}
