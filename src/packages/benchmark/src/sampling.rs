use crate::{median, median_interval};
use std::time::Duration;
use utils::{Result, in_milliseconds};
use web_time::Instant;

/// How precisely, relative to the median, sampling must know the median
/// before it stops.
pub const MEDIAN_PRECISION: f64 = 0.02;
pub const MIN_SAMPLES: usize = 5;
pub const MAX_SAMPLES: usize = 200;

/// Samples `measure` until the median of what `took` says is known to
/// [`MEDIAN_PRECISION`] - from [`MIN_SAMPLES`] to [`MAX_SAMPLES`] - or
/// `time_limit` runs out after the minimum. `minimum_only` stops at the
/// minimum: a run that wants only memory numbers.
pub fn sample_until_precise<T>(
    time_limit: Duration,
    minimum_only: bool,
    took: impl Fn(&T) -> Duration,
    mut measure: impl FnMut() -> Result<T>,
) -> Result<Vec<T>> {
    let started = Instant::now();
    let mut samples: Vec<T> = Vec::new();
    // The median's confidence interval is a bootstrap, costly next to a fast
    // sample: asked again only once the samples grew by a tenth.
    let mut next_check = MIN_SAMPLES;
    while samples.len() < MAX_SAMPLES {
        samples.push(measure()?);
        if samples.len() < next_check {
            continue;
        }
        if minimum_only || started.elapsed() >= time_limit {
            break;
        }
        next_check = samples.len() + (samples.len() / 10).max(1);
        let milliseconds: Vec<f64> = samples
            .iter()
            .map(|sample| in_milliseconds(took(sample)))
            .collect();
        let center = median(&milliseconds).unwrap_or(0.0);
        if median_interval(&milliseconds)
            .is_some_and(|interval| interval.relative_half_width(center) <= MEDIAN_PRECISION)
        {
            break;
        }
    }
    Ok(samples)
}
