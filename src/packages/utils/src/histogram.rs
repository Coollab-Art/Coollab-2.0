use crate::Clamped;
use crate::in_milliseconds;
use std::time::Duration;

/// Sub-buckets per power of two: each bucket spans about 9% of its value,
/// the precision of a quantile read back.
const BUCKETS_PER_OCTAVE: u32 = 8;
/// From 1 ns to 2^40 ns (about 18 minutes); longer durations land in the
/// last bucket.
const OCTAVES: u32 = 40;
const BUCKET_COUNT: usize = (OCTAVES * BUCKETS_PER_OCTAVE) as usize + 1;

/// Durations counted into log-scale buckets: a constant size whatever the
/// number of samples, from which the median, a percentile or the max read
/// back to within a bucket's width.
#[derive(Clone, Debug)]
pub struct DurationHistogram {
    counts: Box<[u64; BUCKET_COUNT]>,
    count: u64,
    total_in_nanoseconds: u128,
    max: Duration,
}

impl Default for DurationHistogram {
    fn default() -> Self {
        Self {
            counts: Box::new([0; BUCKET_COUNT]),
            count: 0,
            total_in_nanoseconds: 0,
            max: Duration::ZERO,
        }
    }
}

impl DurationHistogram {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, duration: Duration) {
        self.counts[bucket_of(duration)] += 1;
        self.count += 1;
        self.total_in_nanoseconds += duration.as_nanos();
        self.max = self.max.max(duration);
    }

    /// Adds `other`'s samples to this one's.
    pub fn merge(&mut self, other: &Self) {
        for (count, other_count) in self.counts.iter_mut().zip(other.counts.iter()) {
            *count += other_count;
        }
        self.count += other.count;
        self.total_in_nanoseconds += other.total_in_nanoseconds;
        self.max = self.max.max(other.max);
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn total(&self) -> Duration {
        Duration::from_nanos(u64::try_from(self.total_in_nanoseconds).unwrap_or(u64::MAX))
    }

    pub fn max(&self) -> Duration {
        self.max
    }

    pub fn median(&self) -> Option<Duration> {
        self.quantile(0.5)
    }

    /// The duration `fraction` of the samples stay under (0.95 for the 95th
    /// percentile), to within a bucket's width; `None` without samples.
    pub fn quantile(&self, fraction: f64) -> Option<Duration> {
        if self.count == 0 {
            return None;
        }
        let rank = quantile_rank(fraction, self.count);
        let mut seen = 0;
        for (bucket, count) in self.counts.iter().enumerate() {
            seen += count;
            if seen >= rank {
                // Never above the largest sample: the last bucket's middle can be.
                return Some(middle_of(bucket).min(self.max));
            }
        }
        Some(self.max)
    }
}

fn bucket_of(duration: Duration) -> usize {
    let nanoseconds = duration.as_nanos().max(1) as f64;
    let bucket = (nanoseconds.log2() * f64::from(BUCKETS_PER_OCTAVE)).floor();
    (bucket as usize).min(BUCKET_COUNT - 1)
}

/// The geometric middle of `bucket`'s range.
fn middle_of(bucket: usize) -> Duration {
    let exponent = (bucket as f64 + 0.5) / f64::from(BUCKETS_PER_OCTAVE);
    Duration::from_nanos(2f64.powf(exponent).round() as u64)
}

/// A histogram's median, 95th percentile and max, in milliseconds: how
/// every timing of ours is shown, so a p95 means one thing everywhere.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct DurationSummary {
    pub median_in_milliseconds: f64,
    pub p95_in_milliseconds: f64,
    pub max_in_milliseconds: f64,
}

impl DurationHistogram {
    /// `None` with nothing recorded: no number is truer than a made-up zero.
    pub fn summary(&self) -> Option<DurationSummary> {
        Some(DurationSummary::new(
            self.median()?,
            self.quantile(0.95)?,
            self.max(),
        ))
    }
}

impl DurationSummary {
    pub fn new(median: Duration, p95: Duration, max: Duration) -> Self {
        Self {
            median_in_milliseconds: in_milliseconds(median),
            p95_in_milliseconds: in_milliseconds(p95),
            max_in_milliseconds: in_milliseconds(max),
        }
    }

    /// Of `durations`, in any order. `None` for no duration.
    pub fn of(mut durations: Vec<Duration>) -> Option<Self> {
        durations.sort();
        Some(Self::new(
            quantile_of_sorted(&durations, 0.5)?,
            quantile_of_sorted(&durations, 0.95)?,
            *durations.last()?,
        ))
    }
}

/// The 1-based rank of the `fraction`-quantile among `count` sorted samples:
/// the smallest sample with at least that share of the samples at or below
/// it - the median of 3 is the 2nd. Every quantile of ours takes this rank,
/// so a p95 means one thing wherever it is shown.
pub fn quantile_rank(fraction: f64, count: u64) -> u64 {
    ((fraction.clamped(0.0, 1.0) * count as f64).ceil() as u64).max(1)
}

/// The `fraction`-quantile of `sorted`, which is in increasing order, by
/// [`quantile_rank`]'s rule. `None` for no value.
pub fn quantile_of_sorted<T: Copy>(sorted: &[T], fraction: f64) -> Option<T> {
    let rank = usize::try_from(quantile_rank(fraction, sorted.len() as u64)).ok()?;
    sorted.get(rank.checked_sub(1)?).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn milliseconds(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// Within a bucket's width: about 9%.
    fn assert_close(actual: Duration, expected: Duration) {
        let ratio = actual.as_secs_f64() / expected.as_secs_f64();
        assert!((0.91..=1.09).contains(&ratio), "{actual:?} vs {expected:?}");
    }

    #[test]
    fn quantiles_read_back_within_a_bucket() {
        let mut histogram = DurationHistogram::new();
        for value in 1..=100 {
            histogram.record(milliseconds(value));
        }
        assert_close(histogram.median().unwrap(), milliseconds(50));
        assert_close(histogram.quantile(0.95).unwrap(), milliseconds(95));
        assert_eq!(histogram.max(), milliseconds(100));
        assert_eq!(histogram.count(), 100);
        assert_eq!(histogram.total(), milliseconds(5050));
    }

    /// The case the median exists for: one hitch doesn't move it.
    #[test]
    fn one_outlier_moves_the_max_not_the_median() {
        let mut histogram = DurationHistogram::new();
        for _ in 0..119 {
            histogram.record(milliseconds(2));
        }
        histogram.record(milliseconds(200));
        assert_close(histogram.median().unwrap(), milliseconds(2));
        assert_close(histogram.quantile(0.95).unwrap(), milliseconds(2));
        assert_eq!(histogram.max(), milliseconds(200));
    }

    #[test]
    fn an_empty_histogram_has_no_quantile() {
        assert!(DurationHistogram::new().median().is_none());
    }

    #[test]
    fn zero_and_huge_durations_stay_in_range() {
        let mut histogram = DurationHistogram::new();
        histogram.record(Duration::ZERO);
        histogram.record(Duration::from_secs(100_000));
        assert_eq!(histogram.count(), 2);
        assert_eq!(histogram.max(), Duration::from_secs(100_000));
    }

    #[test]
    fn merging_is_recording_both() {
        let mut first = DurationHistogram::new();
        let mut second = DurationHistogram::new();
        for value in 1..=50 {
            first.record(milliseconds(value));
        }
        for value in 51..=100 {
            second.record(milliseconds(value));
        }
        first.merge(&second);
        assert_eq!(first.count(), 100);
        assert_close(first.median().unwrap(), milliseconds(50));
    }
}
