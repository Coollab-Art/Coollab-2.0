//! What the GPU, the cache store and the process hold, sampled once a second
//! all session long: the `gpu.resources` window draws it now and over time,
//! `runtime.read_resources` answers with it, and the log gets a sample a
//! minute, so a leak in a long show reads as a rising line.

use runtime::{CacheReport, GpuResourceReport, MemoryBytes, Runtime};
use std::collections::VecDeque;
use std::time::Duration;
use web_time::Instant;

/// An hour of samples, one a second.
const KEPT_SAMPLES: usize = 3600;
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const LOG_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, serde::Serialize)]
pub struct ResourceSample {
    /// Since the session began.
    pub at_in_seconds: f64,
    pub gpu: GpuResourceReport,
    pub cache: CacheReport,
    pub cache_bytes: MemoryBytes,
    /// The process's resident memory, where the OS tells it.
    pub resident_bytes: Option<u64>,
}

pub struct ResourceMonitor {
    started: Instant,
    samples: VecDeque<ResourceSample>,
    last_sampled: Option<Instant>,
    last_logged: Option<Instant>,
}

impl ResourceMonitor {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            samples: VecDeque::new(),
            last_sampled: None,
            last_logged: None,
        }
    }

    /// Takes a sample when a second has passed since the last.
    pub fn sample_if_due(&mut self, runtime: &Runtime) {
        let now = Instant::now();
        if self
            .last_sampled
            .is_some_and(|last| now - last < SAMPLE_INTERVAL)
        {
            return;
        }
        self.last_sampled = Some(now);
        let sample = ResourceSample {
            at_in_seconds: (now - self.started).as_secs_f64(),
            gpu: runtime.gpu_resource_report(),
            cache: runtime.cache_report(),
            cache_bytes: runtime.cache_bytes_in_use(),
            resident_bytes: machine_info::resident_bytes(),
        };
        if self
            .last_logged
            .is_none_or(|last| now - last >= LOG_INTERVAL)
        {
            self.last_logged = Some(now);
            tracing::debug!(
                "resources: {} textures ({} MiB), {} buffers ({} MiB), cache store {} MiB on the GPU and {} MiB in RAM in {} entries, process {} MiB",
                sample.gpu.textures,
                sample.gpu.texture_bytes >> 20,
                sample.gpu.buffers,
                sample.gpu.buffer_bytes >> 20,
                sample.cache_bytes.vram >> 20,
                sample.cache_bytes.ram >> 20,
                sample.cache.entries,
                sample.resident_bytes.unwrap_or(0) >> 20,
            );
        }
        if self.samples.len() == KEPT_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    pub fn latest(&self) -> Option<&ResourceSample> {
        self.samples.back()
    }

    pub fn samples(&self) -> &VecDeque<ResourceSample> {
        &self.samples
    }
}
