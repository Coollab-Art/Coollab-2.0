//! The GPU half of op profiling: each pass of a profiled pull writes a
//! timestamp when it begins and ends, into a query set of a ring of a few,
//! read back a frame or two later without waiting (`OpProfiler`).

use super::OpCallId;
use crate::gpu::wgpu_context::DeviceGeneration;
use crate::graph::PullKind;
use crate::prelude::*;
use derivative::Derivative;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// The passes a pull can time; the passes past it go untimed.
const MAX_TIMED_PASSES_PER_PULL: u32 = 1024;
/// Pulls whose timestamps can be on their way back at once: a frame is two
/// pulls, a step and its render, whose times come back two or three frames
/// later. A pull finding no free slot goes untimed.
const SLOTS: usize = 8;
const BYTES_PER_TIMESTAMP: u64 = 8;

/// The bytes the begin and end timestamps of `passes` passes take.
fn timestamp_bytes(passes: usize) -> u64 {
    passes as u64 * 2 * BYTES_PER_TIMESTAMP
}

/// Where a slot's readback buffer is, set by its `map_async` callback.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum MapState {
    Waiting,
    Mapped,
    Failed,
}

impl MapState {
    fn load(state: &AtomicU8) -> Self {
        match state.load(Ordering::Acquire) {
            value if value == Self::Mapped as u8 => Self::Mapped,
            value if value == Self::Failed as u8 => Self::Failed,
            _ => Self::Waiting,
        }
    }
}

/// A device's timestamp query sets and their readback buffers.
#[derive(Derivative)]
#[derivative(Debug)]
pub(crate) struct GpuTiming {
    generation: DeviceGeneration,
    period_in_nanoseconds: f64,
    #[derivative(Debug = "ignore")]
    slots: Vec<Slot>,
    /// The pulls that opened no pass: they took no GPU time, known at once.
    passless_pulls: Vec<(u64, PullKind)>,
}

struct Slot {
    query_set: wgpu::QuerySet,
    resolve_buffer: PooledBuffer,
    readback_buffer: PooledBuffer,
    in_flight: Option<InFlight>,
}

/// A pull whose timestamps are on their way back.
struct InFlight {
    pull_index: u64,
    kind: PullKind,
    /// The op that opened each pass, in timestamp-pair order.
    pass_ops: Vec<Option<OpCallId>>,
    map_state: Arc<AtomicU8>,
}

/// What a pull's frame encoder times its passes with.
pub struct FrameTimer {
    slot: usize,
    query_set: wgpu::QuerySet,
    resolve_buffer: wgpu::Buffer,
    readback_buffer: wgpu::Buffer,
    /// The op that opened each pass so far.
    pass_ops: Vec<Option<OpCallId>>,
}

/// The timestamps a pass writes: its begin and end, at a pair of indices.
pub struct PassTimestamps {
    query_set: wgpu::QuerySet,
    begin: u32,
}

/// What one pull's passes took on the GPU, once read back.
pub(crate) struct GpuTimes {
    pub pull_index: u64,
    pub kind: PullKind,
    pub by_op: HashMap<OpCallId, Duration>,
    pub total: Duration,
}

impl GpuTiming {
    /// `None` on a device without timestamp queries: profiles have CPU times
    /// only.
    pub(crate) fn new(gpu: &GpuDevice, store: &CacheStore) -> Result<Option<Self>> {
        if !gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return Ok(None);
        }
        let bytes = timestamp_bytes(MAX_TIMED_PASSES_PER_PULL as usize);
        let buffer = |usage| store.acquire_buffer(gpu, &BufferSpec { size: bytes, usage });
        let slots = (0..SLOTS)
            .map(|_| {
                Ok(Slot {
                    query_set: gpu.catch_errors("create the pass timestamp query set", || {
                        gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                            label: Some("pass timestamps"),
                            ty: wgpu::QueryType::Timestamp,
                            count: MAX_TIMED_PASSES_PER_PULL * 2,
                        })
                    })?,
                    resolve_buffer: buffer(
                        wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                    )?,
                    readback_buffer: buffer(
                        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    )?,
                    in_flight: None,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Some(Self {
            generation: gpu.generation,
            period_in_nanoseconds: f64::from(gpu.queue.get_timestamp_period()),
            slots,
            passless_pulls: Vec::new(),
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
            resolve_buffer: (*free.resolve_buffer).clone(),
            readback_buffer: (*free.readback_buffer).clone(),
            pass_ops: Vec::new(),
        })
    }

    /// Ends the timing of a pull: starts reading back `timer`'s timestamps,
    /// or, for a pull that opened no pass, notes it took no GPU time. Call
    /// once the frame that resolved them was submitted.
    pub(crate) fn finish_pull(&mut self, timer: FrameTimer, pull_index: u64, kind: PullKind) {
        let Some(slot) = self.slots.get_mut(timer.slot) else {
            return;
        };
        if timer.pass_ops.is_empty() {
            self.passless_pulls.push((pull_index, kind));
            return;
        }
        let map_state = Arc::new(AtomicU8::new(MapState::Waiting as u8));
        let size = timestamp_bytes(timer.pass_ops.len());
        slot.readback_buffer
            .slice(..size)
            .map_async(wgpu::MapMode::Read, {
                let map_state = map_state.clone();
                move |result| {
                    let state = if result.is_ok() {
                        MapState::Mapped
                    } else {
                        MapState::Failed
                    };
                    map_state.store(state as u8, Ordering::Release);
                }
            });
        slot.in_flight = Some(InFlight {
            pull_index,
            kind,
            pass_ops: timer.pass_ops,
            map_state,
        });
    }

    /// What the finished pulls took - those whose timestamps came back, and
    /// those that opened no pass - and the first failure to read one back.
    /// Never waits.
    pub(crate) fn take_finished(&mut self) -> (Vec<GpuTimes>, Option<Error>) {
        let period = self.period_in_nanoseconds;
        let mut finished: Vec<GpuTimes> = self
            .passless_pulls
            .drain(..)
            .map(|(pull_index, kind)| GpuTimes {
                pull_index,
                kind,
                by_op: HashMap::new(),
                total: Duration::ZERO,
            })
            .collect();
        let mut failure = None;
        for slot in &mut self.slots {
            let Some(in_flight) = &slot.in_flight else {
                continue;
            };
            let read = match MapState::load(&in_flight.map_state) {
                MapState::Waiting => continue,
                MapState::Mapped => {
                    let times = read_times(&slot.readback_buffer, in_flight, period);
                    slot.readback_buffer.unmap();
                    times
                }
                MapState::Failed => Err(internal_error!(
                    "the GPU could not map a pull's timestamps back"
                )),
            };
            slot.in_flight = None;
            match read {
                Ok(times) => finished.push(times),
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
        }
        (finished, failure)
    }
}

impl Drop for Slot {
    /// A readback buffer goes back to the store's pool: never still mapped,
    /// or the next one to get it fails its own mapping.
    fn drop(&mut self) {
        if self.in_flight.is_some() {
            self.readback_buffer.unmap();
        }
    }
}

fn read_times(
    readback_buffer: &wgpu::Buffer,
    in_flight: &InFlight,
    period_in_nanoseconds: f64,
) -> Result<GpuTimes> {
    let bytes = readback_buffer
        .slice(..timestamp_bytes(in_flight.pass_ops.len()))
        .get_mapped_range()
        .internal_context("reading a pull's mapped timestamps")?;
    let timestamp = |bytes: &[u8]| bytes.try_into().map_or(0, u64::from_le_bytes);
    let mut by_op: HashMap<OpCallId, Duration> = HashMap::new();
    let mut total = Duration::ZERO;
    let pairs = bytes.as_chunks::<{ 2 * BYTES_PER_TIMESTAMP as usize }>().0;
    for (op, pair) in in_flight.pass_ops.iter().zip(pairs) {
        let (begin, end) = pair.split_at(BYTES_PER_TIMESTAMP as usize);
        let (begin, end) = (timestamp(begin), timestamp(end));
        let took =
            Duration::from_nanos((end.saturating_sub(begin) as f64 * period_in_nanoseconds) as u64);
        total += took;
        if let Some(op) = op {
            *by_op.entry(op.clone()).or_default() += took;
        }
    }
    Ok(GpuTimes {
        pull_index: in_flight.pull_index,
        kind: in_flight.kind,
        by_op,
        total,
    })
}

impl FrameTimer {
    pub(crate) fn timed_any_pass(&self) -> bool {
        !self.pass_ops.is_empty()
    }

    /// The timestamps of the next pass, which `op` opens.
    pub(crate) fn next_pass_timestamps(&mut self, op: Option<OpCallId>) -> Option<PassTimestamps> {
        let pair = u32::try_from(self.pass_ops.len()).ok()?;
        if pair >= MAX_TIMED_PASSES_PER_PULL {
            return None;
        }
        self.pass_ops.push(op);
        Some(PassTimestamps {
            query_set: self.query_set.clone(),
            begin: pair * 2,
        })
    }

    /// Records, at the end of the pull's commands, the copy of its
    /// timestamps to where they are read back from.
    pub(crate) fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        let Ok(queries) = u32::try_from(self.pass_ops.len() * 2) else {
            return;
        };
        encoder.resolve_query_set(&self.query_set, 0..queries, &self.resolve_buffer, 0);
        encoder.copy_buffer_to_buffer(
            &self.resolve_buffer,
            0,
            &self.readback_buffer,
            0,
            timestamp_bytes(self.pass_ops.len()),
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
