//! What a set of timed samples says, robust to the outliers a busy machine
//! throws in: the median and the median absolute deviation rather than the
//! mean and the standard deviation, a bootstrap interval for the median, and
//! the Mann-Whitney U test for whether two sets differ, which assumes no
//! shape for either.

use serde::{Deserialize, Serialize};

/// The middle of `samples`; the mean of the two middle ones for an even
/// count. `None` for no sample.
pub fn median(samples: &[f64]) -> Option<f64> {
    let sorted = sorted(samples);
    let middle = sorted.len() / 2;
    match sorted.len() {
        0 => None,
        count if count % 2 == 1 => sorted.get(middle).copied(),
        _ => Some((sorted.get(middle - 1)? + sorted.get(middle)?) / 2.0),
    }
}

/// The median absolute deviation from the median: how spread the samples
/// are, one outlier moving it no more than any other sample.
pub fn median_absolute_deviation(samples: &[f64]) -> Option<f64> {
    let center = median(samples)?;
    let deviations: Vec<f64> = samples
        .iter()
        .map(|sample| (sample - center).abs())
        .collect();
    median(&deviations)
}

/// The smallest sample with at least a `fraction` share of the samples at or
/// below it (`utils::quantile_rank`'s rank).
pub fn quantile(samples: &[f64], fraction: f64) -> Option<f64> {
    let sorted = sorted(samples);
    let rank = ((fraction.clamp(0.0, 1.0) * sorted.len() as f64).ceil() as usize).max(1);
    sorted.get(rank - 1).copied()
}

/// A confidence interval: where the true value lies, at the level it was
/// computed for.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Interval {
    pub low: f64,
    pub high: f64,
}

impl Interval {
    /// Its half width relative to `center`: 0.02 for a median known to 2%.
    pub fn relative_half_width(&self, center: f64) -> f64 {
        if center == 0.0 {
            return f64::INFINITY;
        }
        (self.high - self.low) / 2.0 / center.abs()
    }
}

/// A 95% interval for the median of `samples`, by bootstrap: the median of
/// many resamplings, drawn with a fixed seed, so the same samples always
/// give the same interval.
pub fn median_interval(samples: &[f64]) -> Option<Interval> {
    const RESAMPLES: usize = 1000;
    if samples.is_empty() {
        return None;
    }
    let mut random = XorShift(0x9E37_79B9_7F4A_7C15);
    let mut medians: Vec<f64> = (0..RESAMPLES)
        .filter_map(|_| {
            let resample: Vec<f64> = (0..samples.len())
                .filter_map(|_| samples.get(random.below(samples.len())).copied())
                .collect();
            median(&resample)
        })
        .collect();
    medians.sort_by(f64::total_cmp);
    Some(Interval {
        low: quantile(&medians, 0.025)?,
        high: quantile(&medians, 0.975)?,
    })
}

/// What the Mann-Whitney U test says of two sets of samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Comparison {
    /// The chance of sets this different if both came from one
    /// distribution, two-sided: small, and they differ.
    pub p_value: f64,
    /// How much the second set's median moved from the first's: 0.05 for
    /// 5% slower.
    pub relative_change: f64,
}

/// Whether `after` differs from `before`, by ranks: no assumption on the
/// shape of either, so a few outliers sway it no more than any sample. The
/// p-value is the normal approximation, with the correction for ties, fine
/// from about ten samples a side.
pub fn compare(before: &[f64], after: &[f64]) -> Option<Comparison> {
    let (count_before, count_after) = (before.len() as f64, after.len() as f64);
    if before.is_empty() || after.is_empty() {
        return None;
    }
    let mut all: Vec<(f64, bool)> = before
        .iter()
        .map(|&sample| (sample, false))
        .chain(after.iter().map(|&sample| (sample, true)))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Ranks from 1, ties sharing the mean of the ranks they span.
    let mut rank_sum_after = 0.0;
    let mut ties_correction = 0.0;
    let mut start = 0;
    while start < all.len() {
        let value = all.get(start).map_or(0.0, |entry| entry.0);
        let end = all
            .iter()
            .skip(start)
            .position(|entry| entry.0 != value)
            .map_or(all.len(), |offset| start + offset);
        let tied = (end - start) as f64;
        let rank = (start + end + 1) as f64 / 2.0;
        rank_sum_after += rank
            * all
                .get(start..end)
                .map_or(0, |run| run.iter().filter(|entry| entry.1).count()) as f64;
        ties_correction += tied * tied * tied - tied;
        start = end;
    }
    let u_after = rank_sum_after - count_after * (count_after + 1.0) / 2.0;
    let total = count_before + count_after;
    let mean = count_before * count_after / 2.0;
    let variance = count_before * count_after / 12.0
        * ((total + 1.0) - ties_correction / (total * (total - 1.0)));
    let p_value = if variance <= 0.0 {
        1.0
    } else {
        // With a continuity correction of a half towards the mean.
        let z = ((u_after - mean).abs() - 0.5).max(0.0) / variance.sqrt();
        2.0 * (1.0 - standard_normal_cdf(z))
    };
    let (median_before, median_after) = (median(before)?, median(after)?);
    Some(Comparison {
        p_value: p_value.clamp(0.0, 1.0),
        relative_change: if median_before == 0.0 {
            0.0
        } else {
            (median_after - median_before) / median_before
        },
    })
}

fn sorted(samples: &[f64]) -> Vec<f64> {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
}

/// The standard normal distribution's cumulative function, from the error
/// function's approximation by Abramowitz and Stegun (7.1.26), within 1.5e-7.
fn standard_normal_cdf(z: f64) -> f64 {
    let x = z.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let polynomial = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erf = 1.0 - polynomial * (-x * x).exp();
    if z >= 0.0 {
        0.5 * (1.0 + erf)
    } else {
        0.5 * (1.0 - erf)
    }
}

/// A small deterministic generator, for resampling: no dependency for it.
struct XorShift(u64);

impl XorShift {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_of_an_even_count_is_the_mean_of_the_middle_two() {
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[]), None);
    }

    /// The point of the MAD: one wild sample doesn't move it.
    #[test]
    fn one_outlier_barely_moves_the_median_absolute_deviation() {
        let calm = [10.0, 11.0, 9.0, 10.0, 12.0, 8.0, 10.0];
        let with_outlier = [10.0, 11.0, 9.0, 10.0, 12.0, 8.0, 1000.0];
        assert_eq!(median_absolute_deviation(&calm), Some(1.0));
        assert_eq!(median_absolute_deviation(&with_outlier), Some(1.0));
    }

    #[test]
    fn a_tight_set_has_a_narrow_median_interval_and_a_spread_one_a_wide_one() {
        let tight: Vec<f64> = (0..100).map(|index| 100.0 + f64::from(index % 3)).collect();
        let spread: Vec<f64> = (0..100).map(|index| 50.0 + f64::from(index)).collect();
        let narrow = median_interval(&tight).unwrap();
        let wide = median_interval(&spread).unwrap();
        assert!(narrow.relative_half_width(101.0) < 0.01, "{narrow:?}");
        assert!(wide.relative_half_width(100.0) > 0.05, "{wide:?}");
        assert!(narrow.low <= 101.0 && 101.0 <= narrow.high);
    }

    #[test]
    fn two_draws_of_one_distribution_do_not_differ() {
        let first: Vec<f64> = (0..50).map(|index| 100.0 + f64::from(index % 7)).collect();
        let second: Vec<f64> = (0..50)
            .map(|index| 100.0 + f64::from((index + 3) % 7))
            .collect();
        let comparison = compare(&first, &second).unwrap();
        assert!(comparison.p_value > 0.5, "{comparison:?}");
        assert!(comparison.relative_change.abs() < 0.02, "{comparison:?}");
    }

    #[test]
    fn a_ten_percent_slowdown_is_significant() {
        let before: Vec<f64> = (0..30).map(|index| 100.0 + f64::from(index % 5)).collect();
        let after: Vec<f64> = before.iter().map(|sample| sample * 1.1).collect();
        let comparison = compare(&before, &after).unwrap();
        assert!(comparison.p_value < 0.001, "{comparison:?}");
        assert!(
            (comparison.relative_change - 0.1).abs() < 0.01,
            "{comparison:?}"
        );
    }

    /// Worked by hand: the second set's ranks are 3, 4, 6 and 7, so U is
    /// 20 - 10 = 10 against a mean of 6 and a variance of 8, z is
    /// (4 - 0.5) / 2.83 = 1.24, and the two-sided p 0.216 (the exact test
    /// gives 0.23).
    #[test]
    fn a_small_case_gives_the_p_value_worked_by_hand() {
        let comparison = compare(&[1.0, 2.0, 5.0], &[3.0, 4.0, 6.0, 7.0]).unwrap();
        assert!((comparison.p_value - 0.216).abs() < 0.005, "{comparison:?}");
    }

    #[test]
    fn the_normal_cdf_matches_its_table() {
        assert!((standard_normal_cdf(0.0) - 0.5).abs() < 1e-6);
        assert!((standard_normal_cdf(1.96) - 0.975).abs() < 1e-4);
        assert!((standard_normal_cdf(-1.0) - 0.158_655).abs() < 1e-4);
    }
}
