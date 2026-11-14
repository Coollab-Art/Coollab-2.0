//! What the GPU, the cache store and the process hold, sampled once a second
//! all session long, the last hour kept: the `runtime.resources` window draws
//! it now and over time, `runtime.read_resources` answers with it, and with
//! `log.verbose` the log gets a sample a minute, so a leak in a long show
//! reads as a rising line.

use runtime::{GpuAllocatorTotals, HeldResources, Runtime};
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
    /// Asked only while someone looks: wgpu lists every allocation to sum
    /// them.
    pub gpu_allocator: Option<GpuAllocatorTotals>,
    /// The process's resident memory, `None` where the OS would not tell.
    pub process_resident_bytes: Option<u64>,
}

/// What the history keeps of a sample: the few numbers drawn over time.
#[derive(Debug, Clone, Copy)]
pub struct HistoryPoint {
    pub texture_bytes: u64,
    pub buffer_bytes: u64,
    pub cache_vram_bytes: u64,
    pub cache_ram_bytes: u64,
    pub process_resident_bytes: Option<u64>,
}

pub struct ResourceMonitor {
    started: Instant,
    latest: Option<ResourceSample>,
    history: VecDeque<HistoryPoint>,
    last_sampled: Option<Instant>,
    last_logged: Option<Instant>,
}

impl ResourceMonitor {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            latest: None,
            history: VecDeque::new(),
            last_sampled: None,
            last_logged: None,
        }
    }

    /// Takes a sample when a second has passed since the last, with the
    /// driver's allocator totals when `with_allocator` (someone looks).
    pub fn sample_if_due(&mut self, runtime: &Runtime, with_allocator: bool) {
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
            gpu_allocator: with_allocator
                .then(|| runtime.gpu_allocator_totals())
                .flatten(),
            process_resident_bytes: process_resident_bytes(),
        };
        if self
            .last_logged
            .is_none_or(|last| now - last >= LOG_INTERVAL)
        {
            self.last_logged = Some(now);
            log_sample(&sample);
        }
        if self.history.len() == KEPT_SAMPLES {
            self.history.pop_front();
        }
        self.history.push_back(HistoryPoint {
            texture_bytes: sample.held.gpu.texture_bytes,
            buffer_bytes: sample.held.gpu.buffer_bytes,
            cache_vram_bytes: sample.held.cache.bytes.vram,
            cache_ram_bytes: sample.held.cache.bytes.ram,
            process_resident_bytes: sample.process_resident_bytes,
        });
        self.latest = Some(sample);
    }

    pub fn latest(&self) -> Option<&ResourceSample> {
        self.latest.as_ref()
    }

    /// A point a second, the oldest first.
    pub fn history(&self) -> &VecDeque<HistoryPoint> {
        &self.history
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
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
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
