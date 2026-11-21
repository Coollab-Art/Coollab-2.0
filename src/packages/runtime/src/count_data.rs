//! How many of something there are - a Table's rows, a pass's invocations,
//! a draw's instances - known on the CPU, or only on the GPU: a pool's alive
//! count is written there by the pass that appends its particles, and every
//! reader on the GPU (an indirect dispatch, an indirect draw, a shader
//! bounding its invocations) takes it as it is, with no readback.

use crate::buffer_data::storage_buffer_spec;
use crate::buffer_data::storage_pass::StoragePass;
use crate::counters::Counter;
use crate::gpu::cache_store::KeyAsked;
use crate::gpu::readback::{PendingReadback, ReadbackMapping, acquire_readback_buffer};
use crate::prelude::*;

/// A count, known on the CPU or only on the GPU. Cheap to clone.
#[derive(Clone, Debug)]
pub enum CountData {
    Known(u32),
    OnGpu(GpuCount),
}

/// A count only the GPU knows: one `u32` at the start of a buffer, which a
/// shader declares as `var<storage> count: u32` - or `atomic<u32>`, to
/// append through it. Cheap to clone.
#[derive(Clone, Debug)]
pub struct GpuCount {
    buffer: PooledBuffer,
}

/// What a count's buffer holds.
const COUNT_SIZE_IN_BYTES: u64 = size_of::<u32>() as u64;

/// How a pass dispatches its workgroups.
pub(crate) enum Dispatch {
    Direct([u32; 3]),
    /// The workgroup counts, written on the GPU into a buffer an indirect
    /// dispatch reads.
    Indirect(PooledBuffer),
}

/// How a pass draws: its ranges, or the arguments of an indirect draw
/// (`wgpu::util::DrawIndirectArgs` or `DrawIndexedIndirectArgs`).
pub(crate) enum Draw {
    Direct {
        vertices: std::ops::Range<u32>,
        instances: std::ops::Range<u32>,
    },
    Indirect(PooledBuffer),
}

impl GpuCount {
    /// The count at the start of `buffer`.
    pub(crate) fn new(buffer: PooledBuffer) -> Result<Self> {
        if buffer.size() < COUNT_SIZE_IN_BYTES {
            return Err(internal_error!(
                "a count lives in a buffer of {} bytes, too small for a u32",
                buffer.size()
            ));
        }
        Ok(Self { buffer })
    }

    pub(crate) fn buffer(&self) -> &PooledBuffer {
        &self.buffer
    }

    /// The bytes a pass binds it as.
    pub(crate) fn size_in_bytes(&self) -> u64 {
        COUNT_SIZE_IN_BYTES
    }

    /// As `PooledBuffer::bytes_held_alone`.
    pub(crate) fn bytes_held_alone(&self) -> u64 {
        self.buffer.bytes_held_alone()
    }
}

impl CountData {
    /// The count, when the CPU knows it.
    pub fn known(&self) -> Option<u32> {
        match self {
            CountData::Known(count) => Some(*count),
            CountData::OnGpu(_) => None,
        }
    }

    /// A count of `count` elements, a user error past what a `u32` holds:
    /// what a pass dispatches or draws.
    pub fn of_len(count: usize) -> Result<Self> {
        u32::try_from(count).map(CountData::Known).map_err(|_| {
            user_error!(
                "{count} is too many to count on the GPU, which counts up to {}",
                u32::MAX
            )
        })
    }

    /// The buffer a pass binds it from, holding it as a `u32`: uploaded when
    /// it is known.
    pub(crate) fn to_gpu_buffer(&self, ctx: &mut FrameContext<'_>) -> Result<PooledBuffer> {
        match self {
            CountData::Known(count) => ctx.upload_buffer(
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                &count.to_le_bytes(),
            ),
            CountData::OnGpu(count) => Ok(count.buffer.clone()),
        }
    }

    /// The count a pass writes - an atomic it appends through: itself when
    /// it is on the GPU and held alone, otherwise a copy of it, a known one
    /// uploaded (`225-Ownership and In-Place Writes.md`).
    pub(crate) fn into_writable(self, ctx: &mut FrameContext<'_>) -> Result<GpuCount> {
        let source = match self {
            CountData::OnGpu(count) if count.buffer.is_uniquely_held() => {
                ctx.frame.count(Counter::InPlaceWrites);
                return Ok(count);
            }
            CountData::OnGpu(count) => count.buffer,
            CountData::Known(count) => {
                return GpuCount::new(ctx.upload_buffer(
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                    &count.to_le_bytes(),
                )?);
            }
        };
        let copy = ctx
            .store
            .acquire_buffer(ctx.gpu, &storage_buffer_spec(COUNT_SIZE_IN_BYTES))?;
        ctx.frame.count(Counter::BufferCopies);
        ctx.frame
            .encoder()
            .copy_buffer_to_buffer(&source, 0, &copy, 0, COUNT_SIZE_IN_BYTES);
        GpuCount::new(copy)
    }

    /// The count on the CPU: at once when it is known, otherwise the frame
    /// recorded so far submitted with a readback, without waiting for it.
    pub(crate) fn submit_readback(
        &self,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<PendingReadback<u32>> {
        let count = match self {
            CountData::Known(count) => return Ok(PendingReadback::ready(*count)),
            CountData::OnGpu(count) => count,
        };
        ctx.frame.count(Counter::Readbacks);
        let readback = acquire_readback_buffer(ctx, COUNT_SIZE_IN_BYTES)?;
        ctx.frame.encoder().copy_buffer_to_buffer(
            &count.buffer,
            0,
            &readback,
            0,
            COUNT_SIZE_IN_BYTES,
        );
        ctx.frame.flush()?;
        Ok(PendingReadback::in_flight(
            ReadbackMapping::new(readback, ctx.gpu.device.clone(), COUNT_SIZE_IN_BYTES),
            |bytes| count_from_bytes(bytes),
            |count| {
                Data::Value(slots::prelude::Value::Integer(
                    slots::prelude::IntegerValue(i64::from(*count)),
                ))
            },
            ctx.store.clone(),
            key,
            // Read once: a count read back is what its reader keeps.
            KeyAsked::FirstTime,
        ))
    }

    /// The dispatch running `invocations` - one count per dimension - in
    /// workgroups of `workgroup_size`: direct when every count is known,
    /// otherwise indirect, its workgroup counts written on the GPU by a
    /// one-invocation kernel. Only the first dimension may be counted on
    /// the GPU.
    pub(crate) fn dispatch(
        invocations: [&CountData; 3],
        workgroup_size: [u32; 3],
        ctx: &mut FrameContext<'_>,
    ) -> Result<Dispatch> {
        let [x, y, z] = invocations;
        let known_workgroups = |count: &CountData, size: u32, dimension: &str| match count {
            CountData::Known(count) => Ok(workgroups_for(*count, size)),
            CountData::OnGpu(_) => Err(unsupported_error!(
                "dispatching a compute pass whose {dimension} invocation count is only known on the GPU: only x may be"
            )),
        };
        let y = known_workgroups(y, workgroup_size[1], "y")?;
        let z = known_workgroups(z, workgroup_size[2], "z")?;
        let count = match x {
            CountData::Known(count) => {
                return Ok(Dispatch::Direct([
                    workgroups_for(*count, workgroup_size[0]),
                    y,
                    z,
                ]));
            }
            CountData::OnGpu(count) => count,
        };
        let arguments = upload_indirect_arguments(&[0, y, z], ctx)?;
        let kernel = ctx.store.memo(
            Key::of(&("indirect dispatch arguments", workgroup_size[0])),
            || {
                StoragePass::new(
                    ctx.gpu,
                    "indirect dispatch arguments",
                    dispatch_arguments_wgsl(workgroup_size[0]),
                    &[true, false],
                )
            },
        )?;
        kernel.dispatch(
            &[
                (&count.buffer, COUNT_SIZE_IN_BYTES),
                (&arguments, 3 * COUNT_SIZE_IN_BYTES),
            ],
            1,
            ctx,
        )?;
        Ok(Dispatch::Indirect(arguments))
    }

    /// The draw of `vertices` and `instances`, each a start and an end:
    /// direct when every count is known, otherwise indirect, each end only
    /// known on the GPU written into its arguments by a one-invocation
    /// kernel, as the end minus the start, 0 when the end is before the
    /// start. `indexed` when the draw reads an index buffer.
    pub(crate) fn draw(
        vertices: (u32, &CountData),
        instances: (u32, &CountData),
        indexed: bool,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Draw> {
        if let (Some(vertex_end), Some(instance_end)) = (vertices.1.known(), instances.1.known()) {
            return Ok(Draw::Direct {
                vertices: vertices.0..vertex_end,
                instances: instances.0..instance_end,
            });
        }
        let known_count = |(start, end): (u32, &CountData)| {
            end.known().map_or(0, |end| end.saturating_sub(start))
        };
        // Where each count and each start sits in the arguments.
        let (arguments, vertex_slots, instance_slots) = if indexed {
            (
                vec![
                    known_count(vertices),
                    known_count(instances),
                    vertices.0,
                    0,
                    instances.0,
                ],
                (0, 2),
                (1, 4),
            )
        } else {
            (
                vec![
                    known_count(vertices),
                    known_count(instances),
                    vertices.0,
                    instances.0,
                ],
                (0, 2),
                (1, 3),
            )
        };
        let arguments = upload_indirect_arguments(&arguments, ctx)?;
        for ((_, end), (count_slot, start_slot)) in
            [(vertices, vertex_slots), (instances, instance_slots)]
        {
            let CountData::OnGpu(count) = end else {
                continue;
            };
            let kernel = ctx.store.memo(
                Key::of(&("indirect draw arguments", count_slot, start_slot)),
                || {
                    StoragePass::new(
                        ctx.gpu,
                        "indirect draw arguments",
                        draw_arguments_wgsl(count_slot, start_slot),
                        &[true, false],
                    )
                },
            )?;
            kernel.dispatch(
                &[
                    (&count.buffer, COUNT_SIZE_IN_BYTES),
                    (&arguments, arguments.size()),
                ],
                1,
                ctx,
            )?;
        }
        Ok(Draw::Indirect(arguments))
    }
}

/// `ceil(invocations / workgroup_size)`.
fn workgroups_for(invocations: u32, workgroup_size: u32) -> u32 {
    invocations.div_ceil(workgroup_size.max(1))
}

/// The count in the first bytes of a readback.
pub(crate) fn count_from_bytes(bytes: &[u8]) -> Result<u32> {
    let bytes: [u8; 4] = bytes
        .get(..4)
        .and_then(|bytes| bytes.try_into().ok())
        .internal_context("a count read back in fewer than 4 bytes")?;
    Ok(u32::from_le_bytes(bytes))
}

/// A buffer of `arguments`, which an indirect dispatch or draw reads and a
/// kernel completes.
fn upload_indirect_arguments(
    arguments: &[u32],
    ctx: &mut FrameContext<'_>,
) -> Result<PooledBuffer> {
    ctx.upload_buffer(
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
        bytemuck::cast_slice(arguments),
    )
}

/// The kernel writing the workgroups of a dispatch counted on the GPU into
/// its arguments' first slot.
fn dispatch_arguments_wgsl(workgroup_size: u32) -> String {
    format!(
        r"
@group(0) @binding(0) var<storage, read> count: u32;
@group(0) @binding(1) var<storage, read_write> arguments: array<u32>;

@compute @workgroup_size(1)
fn main() {{
    arguments[0] = count / {workgroup_size}u + select(0u, 1u, count % {workgroup_size}u != 0u);
}}
"
    )
}

/// The kernel writing a draw's count, from its end counted on the GPU and
/// its start, already in the arguments.
fn draw_arguments_wgsl(count_slot: u32, start_slot: u32) -> String {
    format!(
        r"
@group(0) @binding(0) var<storage, read> count: u32;
@group(0) @binding(1) var<storage, read_write> arguments: array<u32>;

@compute @workgroup_size(1)
fn main() {{
    let start = arguments[{start_slot}];
    arguments[{count_slot}] = max(count, start) - start;
}}
"
    )
}
