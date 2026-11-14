use benchmark::{
    CountingAllocator, Measurement, ScenarioMeasurements, allocations_on_this_thread,
    in_milliseconds, median, median_interval,
};
use std::time::Duration;
use web_time::Instant;

/// The median a scenario samples until it knows to this, relative.
const MEDIAN_PRECISION: f64 = 0.02;
const MIN_SAMPLES: usize = 5;
const MAX_SAMPLES: usize = 200;
/// Runs before the timed ones: the first frames of a gesture lay out what
/// later ones reuse.
const WARM_UP_RUNS: usize = 3;

/// Times a scenario's action, and counts the heap it takes.
pub(super) struct Sampler {
    allocator: &'static CountingAllocator,
    /// How long the samples of one scenario may go on when its median is not
    /// known to [`MEDIAN_PRECISION`] yet.
    time_limit: Duration,
    /// The minimum of samples, no warm-up: only the memory numbers matter.
    memory_only: bool,
    measured: Option<ScenarioMeasurements>,
}

impl Sampler {
    pub(super) fn new(
        allocator: &'static CountingAllocator,
        time_limit: Duration,
        memory_only: bool,
    ) -> Self {
        Self {
            allocator,
            time_limit,
            memory_only,
            measured: None,
        }
    }

    /// Times `action` again and again - from 5 to 200 samples, until their
    /// median is known to 2% or the time limit runs out - after a few runs
    /// untimed. Its allocations are the UI thread's, which background work
    /// does not blur; its heap peak is the whole process's.
    pub(super) fn repeat(&mut self, mut action: impl FnMut()) {
        if !self.memory_only {
            for _ in 0..WARM_UP_RUNS {
                action();
            }
        }
        let heap_before = self.allocator.reset_peak();
        let allocations_before = allocations_on_this_thread();
        let started = Instant::now();
        let mut samples: Vec<Duration> = Vec::new();
        // The interval is a bootstrap: asked again only once the samples
        // grew by a tenth.
        let mut next_check = MIN_SAMPLES;
        while samples.len() < MAX_SAMPLES {
            let began = Instant::now();
            action();
            samples.push(began.elapsed());
            if samples.len() < next_check {
                continue;
            }
            if self.memory_only || started.elapsed() >= self.time_limit {
                break;
            }
            next_check = samples.len() + (samples.len() / 10).max(1);
            let milliseconds = in_milliseconds(&samples);
            let center = median(&milliseconds).unwrap_or(0.0);
            if median_interval(&milliseconds)
                .is_some_and(|interval| interval.relative_half_width(center) <= MEDIAN_PRECISION)
            {
                break;
            }
        }
        let allocations = allocations_on_this_thread() - allocations_before;
        self.measured = Some(ScenarioMeasurements {
            time: Measurement::from_samples(&samples, &[]),
            heap_peak_bytes: self
                .allocator
                .counts()
                .peak_bytes
                .saturating_sub(heap_before) as u64,
            allocations_per_sample: allocations as f64 / samples.len() as f64,
        });
    }

    /// What the last [`Self::repeat`] measured.
    pub(super) fn take_measured(&mut self) -> Option<ScenarioMeasurements> {
        self.measured.take()
    }
}
