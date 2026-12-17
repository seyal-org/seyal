//! Latency statistics: nearest-rank percentiles (the same rule as `scripts/perf-harness.py`, so the
//! harness and the helper agree on p50/p95/p99) and subtraction of the capture floor.

use serde_json::{Value, json};

/// Nearest-rank percentile of an ascending slice (`p` in 0..=100); no interpolation.
pub(crate) fn nearest_rank(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted.get(rank - 1).copied()
}

/// Summary of a sample set, in the unit of the samples.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Summary {
    pub(crate) n: usize,
    pub(crate) p50: f64,
    pub(crate) p95: f64,
    pub(crate) p99: f64,
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) mean: f64,
    pub(crate) stdev: f64,
}

impl Summary {
    /// `None` for an empty set or one holding a NaN (a bad measurement is never summarised).
    pub(crate) fn of(samples: &[f64]) -> Option<Summary> {
        if samples.is_empty() || samples.iter().any(|v| v.is_nan()) {
            return None;
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        let mean = sorted.iter().sum::<f64>() / n as f64;
        let stdev = if n > 1 {
            (sorted.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0)).sqrt()
        } else {
            0.0
        };
        Some(Summary {
            n,
            p50: nearest_rank(&sorted, 50.0)?,
            p95: nearest_rank(&sorted, 95.0)?,
            p99: nearest_rank(&sorted, 99.0)?,
            min: *sorted.first()?,
            max: *sorted.last()?,
            mean,
            stdev,
        })
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({
            "n": self.n, "p50": self.p50, "p95": self.p95, "p99": self.p99,
            "min": self.min, "max": self.max, "mean": self.mean, "stdev": self.stdev,
        })
    }
}

/// Raw latencies minus the capture floor. A sample below the floor cannot be a real negative
/// latency, so it is clamped to zero and counted: many clamps mean the floor is too high.
pub(crate) fn subtract_floor(raw_ms: &[f64], floor_ms: f64) -> (Vec<f64>, usize) {
    let mut clamped = 0;
    let out = raw_ms
        .iter()
        .map(|raw| {
            let v = raw - floor_ms;
            if v < 0.0 {
                clamped += 1;
                0.0
            } else {
                v
            }
        })
        .collect();
    (out, clamped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_matches_the_harness_rule() {
        let s: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(nearest_rank(&s, 50.0), Some(50.0));
        assert_eq!(nearest_rank(&s, 95.0), Some(95.0));
        assert_eq!(nearest_rank(&s, 99.0), Some(99.0));
        assert_eq!(nearest_rank(&[7.0], 99.0), Some(7.0));
        assert_eq!(nearest_rank(&[], 50.0), None);
    }

    #[test]
    fn summary_sorts_and_measures_spread() {
        let s = Summary::of(&[3.0, 1.0, 2.0, 4.0]).expect("summary");
        assert_eq!((s.n, s.min, s.max, s.p50), (4, 1.0, 4.0, 2.0));
        assert!((s.mean - 2.5).abs() < 1e-12);
        assert!((s.stdev - (5.0_f64 / 3.0).sqrt()).abs() < 1e-12);
        assert_eq!(Summary::of(&[5.0]).expect("one").stdev, 0.0);
    }

    #[test]
    fn summary_refuses_empty_and_nan() {
        assert!(Summary::of(&[]).is_none());
        assert!(Summary::of(&[1.0, f64::NAN]).is_none());
    }

    #[test]
    fn floor_is_subtracted_and_clamps_are_counted() {
        let (out, clamped) = subtract_floor(&[10.0, 8.0, 5.0], 8.0);
        assert_eq!(out, vec![2.0, 0.0, 0.0]);
        assert_eq!(clamped, 1);
    }
}
