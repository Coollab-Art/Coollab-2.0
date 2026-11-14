//! The GPU half of op profiling: each pass of a profiled pull writes a
//! timestamp when it begins and ends, into a query set of a ring of a few,
//! read back a few frames later without waiting (`OpProfiler`).

use super::SampleId;
use crate::gpu::wgpu_context::DeviceGeneration;
use crate::graph::PullKind;
use crate::prelude::*;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// Passes a pull can time; the passes past it go untimed.
const PASSES_PER_PULL: u32 = 1024;
/// Pulls whose timestamps can be on their way back at once: one being read
/// back while the next ones run.
const SLOTS: usize = 3;
const BYTES_PER_TIMESTAMP: u64 = 8;

const WAITING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// A device's timestamp query sets and their readback buffers.
pub(crate) struct GpuTiming {
    generation: DeviceGeneration,
    period_in_nanoseconds: f64,
    slots: Vec<Slot>,
}

impl std::fmt::Debug for GpuTiming {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let in_flight = self.slots.iter().filter(|slot| slot.in_flight.is_some()).count();
        write!(formatter, "GpuTiming {{ in_flight: {in_flight} }}")
    }
}

struct Slot {
    query_set: wgpu::QuerySet,
    resolve: PooledBuffer,
    readback: PooledBuffer,
    in_flight: Option<InFlight>,
}

/// A pull whose timestamps are on their way back.
struct InFlight {
    pull_index: u64,
    phase: PullKind,
    /// What ran each pass, in timestamp-pair order.
    owners: Vec<Option<SampleId>>,
    map_state: Arc<AtomicU8>,
}

/// What a pull's frame encoder times its passes with.
pub struct FrameTimer {
    slot: usize,
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// What ran each pass so far.
    owners: Vec<Option<SampleId>>,
    /// The op running now: what a pass opened now is timed for.
    owner: Option<SampleId>,
}

/// The timestamps a pass writes: its begin and end, at a pair of indices.
pub struct PassTimestamps {
    query_set: wgpu::QuerySet,
    begin: u32,
}

/// What one pull's passes took on the GPU, once read back.
pub(crate) struct GpuTimes {
    pub pull_index: u64,
    pub phase: PullKind,
    pub by_op: HashMap<SampleId, Duration>,
    pub total: Duration,
}

impl GpuTiming {
    /// `None` on a device without timestamp queries: profiles have CPU times
    /// only.
    pub(crate) fn new(gpu: &GpuDevice, store: &CacheStore) -> Result<Option<Self>> {
        if !gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return Ok(None);
        }
        let bytes = u64::from(PASSES_PER_PULL) * 2 * BYTES_PER_TIMESTAMP;
        let buffer = |usage| store.acquire_buffer(gpu, &BufferSpec { size: bytes, usage });
        let slots = (0..SLOTS)
            .map(|_| {
                Ok(Slot {
                    query_set: gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                        label: Some("pass timestamps"),
                        ty: wgpu::QueryType::Timestamp,
                        count: PASSES_PER_PULL * 2,
                    }),
                    resolve: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC)?,
                    readback: buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST)?,
                    in_flight: None,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Some(Self {
            generation: gpu.generation,
            period_in_nanoseconds: f64::from(gpu.queue.get_timestamp_period()),
            slots,
        }))
    }

    pub(crate) fn is_for(&self, gpu: &GpuDevice) -> bool {
        self.generation == gpu.generation
    }

    /// A free slot's timer: `None` while every slot's timestamps are still on
    /// their way back, which leaves the pull untimed.
    pub(crate) fn start(&mut self) -> Option<FrameTimer> {
        let (slot, free) = self
            .slots
            .iter()
            .enumerate()
            .find(|(_, slot)| slot.in_flight.is_none())?;
        Some(FrameTimer {
            slot,
            query_set: free.query_set.clone(),
            resolve: (*free.resolve).clone(),
            readback: (*free.readback).clone(),
            owners: Vec::new(),
            owner: None,
        })
    }

    /// Asks for `timer`'s timestamps back, once the frame that resolved them
    /// was submitted.
    pub(crate) fn submitted(&mut self, timer: FrameTimer, pull_index: u64, phase: PullKind) {
        let Some(slot) = self.slots.get_mut(timer.slot) else {
            return;
        };
        if timer.owners.is_empty() {
            return;
        }
        let map_state = Arc::new(AtomicU8::new(WAITING));
        let size = timer.owners.len() as u64 * 2 * BYTES_PER_TIMESTAMP;
        slot.readback.slice(..size).map_async(wgpu::MapMode::Read, {
            let map_state = map_state.clone();
            move |result| {
                map_state.store(if result.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
            }
        });
        slot.in_flight = Some(InFlight {
            pull_index,
            phase,
            owners: timer.owners,
            map_state,
        });
    }

    /// What the pulls whose timestamps came back took. Never waits.
    pub(crate) fn take_finished(&mut self) -> Result<Vec<GpuTimes>> {
        let period = self.period_in_nanoseconds;
        let mut finished = Vec::new();
        for slot in &mut self.slots {
            let Some(in_flight) = &slot.in_flight else {
                continue;
            };
            match in_flight.map_state.load(Ordering::Acquire) {
                WAITING => continue,
                MAPPED => {
                    let times = read_times(&slot.readback, in_flight, period);
                    slot.readback.unmap();
                    slot.in_flight = None;
                    finished.push(times?);
                }
                _ => {
                    slot.in_flight = None;
                    return Err(internal_error!("the GPU could not map a pull's timestamps back"));
                }
            }
        }
        Ok(finished)
    }
}

fn read_times(
    readback: &wgpu::Buffer,
    in_flight: &InFlight,
    period_in_nanoseconds: f64,
) -> Result<GpuTimes> {
    let size = in_flight.owners.len() as u64 * 2 * BYTES_PER_TIMESTAMP;
    let bytes = readback
        .slice(..size)
        .get_mapped_range()
        .map_err(|error| internal_error!("a pull's timestamps are not readable: {error}"))?;
    let timestamps: Vec<u64> = bytes
        .as_chunks::<{ BYTES_PER_TIMESTAMP as usize }>()
        .0
        .iter()
        .map(|chunk| u64::from_le_bytes(*chunk))
        .collect();
    let mut by_op: HashMap<SampleId, Duration> = HashMap::new();
    let mut total = Duration::ZERO;
    for (owner, &[begin, end]) in in_flight.owners.iter().zip(timestamps.as_chunks::<2>().0) {
        let took = Duration::from_nanos((end.saturating_sub(begin) as f64 * period_in_nanoseconds) as u64);
        total += took;
        if let Some(owner) = owner {
            *by_op.entry(owner.clone()).or_default() += took;
        }
    }
    Ok(GpuTimes {
        pull_index: in_flight.pull_index,
        phase: in_flight.phase,
        by_op,
        total,
    })
}

impl FrameTimer {
    pub(crate) fn timed_any_pass(&self) -> bool {
        !self.owners.is_empty()
    }

    /// The op whose passes are timed from now; returns the one before.
    pub(crate) fn set_owner(&mut self, owner: Option<SampleId>) -> Option<SampleId> {
        std::mem::replace(&mut self.owner, owner)
    }

    pub(crate) fn next_pass(&mut self) -> Option<PassTimestamps> {
        let pair = u32::try_from(self.owners.len()).ok()?;
        if pair >= PASSES_PER_PULL {
            return None;
        }
        self.owners.push(self.owner.clone());
        Some(PassTimestamps {
            query_set: self.query_set.clone(),
            begin: pair * 2,
        })
    }

    /// Records, at the end of the pull's commands, the copy of its
    /// timestamps to where they are read back from.
    pub(crate) fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        let Ok(queries) = u32::try_from(self.owners.len() * 2) else {
            return;
        };
        if queries == 0 {
            return;
        }
        encoder.resolve_query_set(&self.query_set, 0..queries, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(
            &self.resolve,
            0,
            &self.readback,
            0,
            u64::from(queries) * BYTES_PER_TIMESTAMP,
        );
    }
}

impl PassTimestamps {
    pub fn render(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(self.begin),
            end_of_pass_write_index: Some(self.begin + 1),
        }
    }

    pub fn compute(&self) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(self.begin),
            end_of_pass_write_index: Some(self.begin + 1),
        }
    }
}
