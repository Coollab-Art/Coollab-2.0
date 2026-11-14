//! What the GPU, the cache store and the process hold, sampled once a second
//! all session long, the last hour kept: the `runtime.resources` window draws
//! it now and over time, `runtime.read_resources` answers with it, and with
//! `log.verbose` the log gets a sample a minute, so a leak in a long show
//! reads as a rising line.

use runtime::{HeldResources, Runtime};
use std::collections::VecDeque;
use std::time::Duration;
use utils::in_mebibytes;
use web_time::Instant;

/// An hour of samples, one a second.
const KEPT_SAMPLES: usize = 3600;
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const LOG_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, serde::Serialize)]
pub struct ResourceSample {
    pub since_start_in_seconds: f64,
    pub held: HeldResources,
    /// The process's resident memory, `None` where the OS would not tell.
    pub process_resident_bytes: Option<u64>,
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
            since_start_in_seconds: (now - self.started).as_secs_f64(),
            held: runtime.held_resources(),
            process_resident_bytes: process_resident_bytes(),
        };
        if self
            .last_logged
            .is_none_or(|last| now - last >= LOG_INTERVAL)
        {
            self.last_logged = Some(now);
            log_sample(&sample);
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

#[cfg(not(target_arch = "wasm32"))]
fn process_resident_bytes() -> Option<u64> {
    machine_info::process_resident_bytes().ok()
}

/// A browser tells a page nothing of its process.
#[cfg(target_arch = "wasm32")]
fn process_resident_bytes() -> Option<u64> {
    None
}

fn log_sample(sample: &ResourceSample) {
    let (gpu, cache) = (&sample.held.gpu, &sample.held.cache);
    let process = sample
        .process_resident_bytes
        .map_or("unknown".to_owned(), |bytes| {
            format!("{:.0} MiB", in_mebibytes(bytes))
        });
    tracing::debug!(
        "resources: {} textures ({:.0} MiB), {} buffers ({:.0} MiB), cache store {:.0} MiB on the GPU and {:.0} MiB in RAM in {} entries, process {process}",
        gpu.textures,
        in_mebibytes(gpu.texture_bytes),
        gpu.buffers,
        in_mebibytes(gpu.buffer_bytes),
        in_mebibytes(cache.bytes.vram),
        in_mebibytes(cache.bytes.ram),
        cache.entries,
    );
}
