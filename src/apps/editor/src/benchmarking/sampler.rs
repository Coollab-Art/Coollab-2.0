use benchmark::{
    CountingAllocator, Measurement, ScenarioMeasurements, allocations_on_this_thread,
    sample_until_precise,
};
use std::time::Duration;
use utils::Result;
use web_time::Instant;

/// Runs before the timed ones: the first frames of a gesture lay out what
/// later ones reuse.
const WARM_UP_RUNS: usize = 3;

/// Times a scenario's action, and counts the heap it takes.
pub(super) struct Sampler {
    allocator: &'static CountingAllocator,
    /// How long one scenario's samples may go on when its median is not
    /// known precisely enough yet.
    time_limit: Duration,
    /// The minimum of samples, no warm-up: only the memory numbers matter.
    memory_only: bool,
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
        }
    }

    /// Times `action` again and again until its median is known
    /// (`benchmark::sample_until_precise`), after a few runs untimed. Its
    /// allocations are the UI thread's, which background work does not blur;
    /// its heap peak is the whole process's.
    pub(super) fn measure(&self, mut action: impl FnMut()) -> Result<ScenarioMeasurements> {
        if !self.memory_only {
            for _ in 0..WARM_UP_RUNS {
                action();
            }
        }
        let heap_before = self.allocator.reset_peak();
        let allocations_before = allocations_on_this_thread();
        let samples = sample_until_precise(
            self.time_limit,
            self.memory_only,
            |took: &Duration| *took,
            || {
                let sample_started = Instant::now();
                action();
                Ok(sample_started.elapsed())
            },
        )?;
        let allocations = allocations_on_this_thread() - allocations_before;
        Ok(ScenarioMeasurements {
            time: Measurement::from_samples(&samples, &[]),
            heap_peak_bytes: self
                .allocator
                .counts()
                .peak_bytes
                .saturating_sub(heap_before) as u64,
            allocations_per_sample: allocations as f64 / samples.len() as f64,
        })
    }
}
