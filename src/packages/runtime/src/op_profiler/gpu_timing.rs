//! The GPU half of op profiling: each pass of a profiled pull writes a
//! timestamp when it begins and ends, into the query sets of one slot of a
//! ring of a few, read back a frame or two later without waiting
//! (`OpProfiler`). A slot gets another query set whenever a pull opens more
//! passes than it has room for, so no pass goes untimed.

use super::OpCallId;
use crate::gpu::wgpu_context::DeviceGeneration;
use crate::graph::PullKind;
use crate::prelude::*;
use derivative::Derivative;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// The passes one query set times: a pull opening more gets another.
const PASSES_PER_QUERY_SET: u32 = 1024;
/// Pulls whose timestamps can be on their way back at once: a frame is two
/// pulls, a step and its render, whose times come back two or three frames
/// later. A pull finding no free slot is `PullGpuTime::Untimed`.
const SLOTS: usize = 8;
const BYTES_PER_TIMESTAMP: u64 = 8;

// Each query set resolves at an offset the resolve buffer accepts, and holds
// no more queries than wgpu allows.
const _: () = {
    assert!(
        timestamp_bytes(PASSES_PER_QUERY_SET as usize)
            .is_multiple_of(wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT)
    );
    assert!(PASSES_PER_QUERY_SET * 2 <= wgpu::QUERY_SET_MAX_QUERIES);
};

/// The bytes the begin and end timestamps of `passes` passes take.
const fn timestamp_bytes(passes: usize) -> u64 {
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
pub(super) struct GpuTiming {
    generation: DeviceGeneration,
    period_in_nanoseconds: f64,
    #[derivative(Debug = "ignore")]
    slots: Vec<Slot>,
}

struct Slot {
    queries: TimestampQueries,
    in_flight: Option<InFlight>,
}

/// Where a pull's passes write their timestamps, and the buffers they are
/// read back through, big enough for every query set.
#[derive(Clone)]
struct TimestampQueries {
    query_sets: Vec<wgpu::QuerySet>,
    resolve_buffer: PooledBuffer,
    readback_buffer: PooledBuffer,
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
    /// The slot's query sets, grown when the pull opens more passes. The
    /// slot keeps them once the pull's timestamps are read back.
    queries: TimestampQueries,
    /// The op that opened each pass so far.
    pass_ops: Vec<Option<OpCallId>>,
    /// Why a query set could not be added: the passes after it went
    /// untimed, so the pull is.
    failure: Option<Error>,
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
    pub(super) fn new(gpu: &GpuDevice, store: &CacheStore) -> Result<Option<Self>> {
        if !gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return Ok(None);
        }
        let slots = (0..SLOTS)
            .map(|_| {
                Ok(Slot {
                    queries: TimestampQueries::new(gpu, store)?,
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

    pub(super) fn is_for(&self, gpu: &GpuDevice) -> bool {
        self.generation == gpu.generation
    }

    /// A free slot's timer: `None` while every slot's timestamps are still on
    /// their way back, which leaves the pull untimed.
    pub(super) fn start(&mut self) -> Option<FrameTimer> {
        let (slot, free) = self
            .slots
            .iter()
            .enumerate()
            .find(|(_, slot)| slot.in_flight.is_none())?;
        Some(FrameTimer {
            slot,
            queries: free.queries.clone(),
            pass_ops: Vec::new(),
            failure: None,
        })
    }

    /// Starts reading back `timer`'s timestamps, of a pull that timed a
    /// pass, and keeps the query sets it added: call once the frame that
    /// resolved them was submitted.
    pub(super) fn read_back(&mut self, timer: FrameTimer, pull_index: u64, kind: PullKind) {
        let Some(slot) = self.slots.get_mut(timer.slot) else {
            return;
        };
        slot.queries = timer.queries;
        let map_state = Arc::new(AtomicU8::new(MapState::Waiting as u8));
        let size = timestamp_bytes(timer.pass_ops.len());
        slot.queries
            .readback_buffer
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

    /// What the pulls whose timestamps came back took, and the first failure
    /// to read one back. Never waits.
    pub(super) fn take_finished(&mut self) -> (Vec<GpuTimes>, Option<Error>) {
        let period = self.period_in_nanoseconds;
        let mut finished = Vec::new();
        let mut failure = None;
        for slot in &mut self.slots {
            let Some(in_flight) = &slot.in_flight else {
                continue;
            };
            let read = match MapState::load(&in_flight.map_state) {
                MapState::Waiting => continue,
                MapState::Mapped => {
                    let times = read_times(&slot.queries.readback_buffer, in_flight, period);
                    slot.queries.readback_buffer.unmap();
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
            self.queries.readback_buffer.unmap();
        }
    }
}

impl TimestampQueries {
    fn new(gpu: &GpuDevice, store: &CacheStore) -> Result<Self> {
        let (resolve_buffer, readback_buffer) = timestamp_buffers(gpu, store, 1)?;
        Ok(Self {
            query_sets: vec![new_query_set(gpu)?],
            resolve_buffer,
            readback_buffer,
        })
    }

    /// Adds a query set, and buffers big enough for every one.
    fn grow(&mut self, gpu: &GpuDevice, store: &CacheStore) -> Result<()> {
        let query_set = new_query_set(gpu)?;
        let (resolve_buffer, readback_buffer) =
            timestamp_buffers(gpu, store, self.query_sets.len() + 1)?;
        self.query_sets.push(query_set);
        self.resolve_buffer = resolve_buffer;
        self.readback_buffer = readback_buffer;
        Ok(())
    }
}

fn new_query_set(gpu: &GpuDevice) -> Result<wgpu::QuerySet> {
    gpu.catch_errors("create the pass timestamp query set", || {
        gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("pass timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: PASSES_PER_QUERY_SET * 2,
        })
    })
}

/// The resolve and readback buffers of `query_sets` query sets.
fn timestamp_buffers(
    gpu: &GpuDevice,
    store: &CacheStore,
    query_sets: usize,
) -> Result<(PooledBuffer, PooledBuffer)> {
    let size = timestamp_bytes(query_sets * PASSES_PER_QUERY_SET as usize);
    let buffer = |usage| store.acquire_buffer(gpu, &BufferSpec { size, usage });
    Ok((
        buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC)?,
        buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST)?,
    ))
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
    /// It timed a pass, or failed to time one (`take_failure`): either way,
    /// the pull opened one.
    pub(crate) fn opened_any_pass(&self) -> bool {
        !self.pass_ops.is_empty() || self.failure.is_some()
    }

    /// Why a pass could not be timed: the pull's GPU time is then unknown.
    pub(crate) fn take_failure(&mut self) -> Option<Error> {
        self.failure.take()
    }

    /// The timestamps of the next pass, which `op` opens, in a query set
    /// added when the pull filled the others. `None` once one could not be
    /// added (`take_failure`).
    pub(crate) fn next_pass_timestamps(
        &mut self,
        gpu: &GpuDevice,
        store: &CacheStore,
        op: Option<OpCallId>,
    ) -> Option<PassTimestamps> {
        if self.failure.is_some() {
            return None;
        }
        match self.add_pass(gpu, store, op) {
            Ok(timestamps) => Some(timestamps),
            Err(error) => {
                self.failure = Some(error.context("timing one more pass of a profiled pull"));
                None
            }
        }
    }

    fn add_pass(
        &mut self,
        gpu: &GpuDevice,
        store: &CacheStore,
        op: Option<OpCallId>,
    ) -> Result<PassTimestamps> {
        let pass_index = u32::try_from(self.pass_ops.len())
            .internal_context("a pull opening more passes than a u32 counts")?;
        let set_index = (pass_index / PASSES_PER_QUERY_SET) as usize;
        if set_index == self.queries.query_sets.len() {
            self.queries.grow(gpu, store)?;
        }
        let query_set = (self.queries.query_sets.get(set_index))
            .internal_context("a pass timed in a query set never added")?
            .clone();
        self.pass_ops.push(op);
        Ok(PassTimestamps {
            query_set,
            begin: pass_index % PASSES_PER_QUERY_SET * 2,
        })
    }

    /// Records, at the end of the pull's commands, the copy of its
    /// timestamps to where they are read back from.
    pub(crate) fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.failure.is_some() {
            return;
        }
        let TimestampQueries {
            query_sets,
            resolve_buffer,
            readback_buffer,
        } = &self.queries;
        let passes_per_set = PASSES_PER_QUERY_SET as usize;
        for (index, (passes, query_set)) in self
            .pass_ops
            .chunks(passes_per_set)
            .zip(query_sets)
            .enumerate()
        {
            // A chunk holds at most `PASSES_PER_QUERY_SET` passes, whose
            // queries fit a `u32` (the const assert above).
            let queries = (passes.len() * 2) as u32;
            let offset = timestamp_bytes(index * passes_per_set);
            encoder.resolve_query_set(query_set, 0..queries, resolve_buffer, offset);
        }
        encoder.copy_buffer_to_buffer(
            resolve_buffer,
            0,
            readback_buffer,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::gpu::frame_encoder::RunningOp;
    use crate::graph::{CallPath, in_frame};
    use crate::operations::prelude::{DataFunctionCode, ExecutableBuilder, OperationKind};

    /// A pull opening more passes than a query set holds times every one:
    /// the last pass, past the first query set, has its GPU time.
    #[test]
    fn a_pull_opening_more_passes_than_a_query_set_holds_times_them_all() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let last = OpCallId {
            function: ExecutableBuilder::new()
                .add(DataFunctionCode::default())
                .unwrap(),
            op: OpIndex(0),
            call_path: CallPath::entry(),
        };
        in_frame(&runtime, &store, 1, |ctx| {
            let Some(mut timing) = GpuTiming::new(ctx.gpu, ctx.store).unwrap() else {
                return; // Profiles have CPU times only on such a device.
            };
            ctx.frame.start_timing(timing.start());
            for _ in 0..PASSES_PER_QUERY_SET {
                ctx.frame.begin_compute_pass(None);
            }
            ctx.frame.enter_op(RunningOp {
                kind: OperationKind::ComputePass,
                id: Some(last.clone()),
            });
            ctx.frame.begin_compute_pass(None);
            let mut timer = ctx.frame.finish_timing().unwrap();
            assert!(timer.take_failure().is_none());
            ctx.frame.flush().unwrap();
            timing.read_back(timer, 0, PullKind::Step);
            ctx.gpu.wait_until_idle().unwrap();
            let (times, failure) = timing.take_finished();
            assert!(failure.is_none(), "{failure:?}");
            assert!(times[0].by_op.contains_key(&last), "{:?}", times[0].by_op);
        });
    }
}
