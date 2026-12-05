//! How a pass dispatches or draws: directly when every count is known on the
//! CPU, otherwise indirectly, its arguments completed on the GPU by a
//! one-invocation kernel reading each count there, clamped to its capacity.

use crate::count_data::{COUNT_SIZE_IN_BYTES, GpuCount};
use crate::gpu::buffer_pipeline::{PerElementPipeline, StorageAccess};
use crate::prelude::*;
use std::hash::Hash;

/// How a compute pass dispatches its workgroups.
pub(crate) enum Dispatch {
    Direct([u32; 3]),
    /// The workgroup counts, written on the GPU into a buffer an indirect
    /// dispatch reads.
    Indirect(PooledBuffer),
}

/// How a render pass draws: its ranges, or the arguments of an indirect draw
/// (`wgpu::util::DrawIndirectArgs` or `DrawIndexedIndirectArgs`).
pub(crate) enum Draw {
    Direct {
        vertices: std::ops::Range<u32>,
        instances: std::ops::Range<u32>,
    },
    Indirect(PooledBuffer),
}

impl Dispatch {
    /// The dispatch running `invocations` - one count per dimension - in
    /// workgroups of `workgroup_size`: `None` when a known count of 0, or a
    /// count on the GPU of a capacity of 0, leaves nothing to run; direct
    /// when every count is known, otherwise indirect, its workgroup counts
    /// written on the GPU. Only the first dimension may
    /// be counted on the GPU, and its capacity is what the GPU's limit on
    /// workgroups per dimension is checked against: past it, an indirect
    /// dispatch would silently run nothing. Workgroups along x past that limit
    /// are spread over rows along y, or refused, as `past_limit` says.
    pub(crate) fn new(
        invocations: [&CountData; 3],
        workgroup_size: [u32; 3],
        past_limit: WorkgroupsPastLimit,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Option<Self>> {
        if workgroup_size.contains(&0) {
            return Err(internal_error!(
                "a compute pass dispatched in workgroups of {workgroup_size:?}: a workgroup holds at least one invocation per dimension"
            ));
        }
        let limit = ctx.gpu.device.limits().max_compute_workgroups_per_dimension;
        let workgroups = |invocations: u32, size: u32, dimension: &str| {
            let workgroups = invocations.div_ceil(size);
            if workgroups > limit {
                return Err(user_error!(
                    "dispatching {invocations} invocations along {dimension}, in workgroups of {size}, takes {workgroups} workgroups, past the {limit} this GPU runs"
                )
                .fix("run fewer invocations"));
            }
            Ok(workgroups)
        };
        let known_workgroups = |count: &CountData, size: u32, dimension: &str| match count {
            CountData::Known(count) => workgroups(*count, size, dimension),
            CountData::OnGpu(_) => Err(unsupported_error!(
                "dispatching a compute pass whose {dimension} invocation count is only known on the GPU: only x may be"
            )),
        };
        let y = known_workgroups(invocations[1], workgroup_size[1], "y")?;
        let z = known_workgroups(invocations[2], workgroup_size[2], "z")?;
        let spreads = past_limit == WorkgroupsPastLimit::SpreadOverY && y == 1 && z == 1;
        // The workgroups along x and y running `invocations` along x.
        let along_x = |invocations: u32| -> Result<[u32; 2]> {
            if !spreads {
                return Ok([workgroups(invocations, workgroup_size[0], "x")?, y]);
            }
            let along_x = invocations.div_ceil(workgroup_size[0]);
            let rows = along_x.div_ceil(limit);
            if rows > limit {
                return Err(user_error!(
                    "dispatching {invocations} invocations in workgroups of {}, {along_x} workgroups, past the {limit} by {limit} this GPU runs",
                    workgroup_size[0]
                )
                .fix("run fewer invocations"));
            }
            Ok([along_x.min(limit), rows])
        };
        let count = match invocations[0] {
            CountData::Known(count) => {
                let [x, y] = along_x(*count)?;
                let direct = [x, y, z];
                return Ok((!direct.contains(&0)).then_some(Dispatch::Direct(direct)));
            }
            CountData::OnGpu(count) if y == 0 || z == 0 || count.capacity() == 0 => {
                return Ok(None);
            }
            CountData::OnGpu(count) => count,
        };
        if count.capacity() == u32::MAX {
            return Err(unsupported_error!(
                "dispatching a compute pass by a count on the GPU that counts no buffer: nothing bounds how many workgroups it runs"
            ));
        }
        along_x(count.capacity())?;
        // The capacity after the arguments, where the kernel reads it.
        let arguments = upload_indirect_arguments(&[0, y, z, count.capacity()], ctx)?;
        let spread_over = spreads.then_some(limit);
        complete_arguments(
            ctx,
            &("dispatch", workgroup_size[0], spread_over),
            || dispatch_arguments_wgsl(workgroup_size[0], spread_over),
            count,
            &arguments,
        )?;
        Ok(Some(Dispatch::Indirect(arguments)))
    }

    /// Records it into `pass`, on the pipeline and bind groups set there.
    pub(crate) fn record(&self, pass: &mut wgpu::ComputePass<'_>) {
        match self {
            Dispatch::Direct([x, y, z]) => pass.dispatch_workgroups(*x, *y, *z),
            Dispatch::Indirect(arguments) => pass.dispatch_workgroups_indirect(arguments, 0),
        }
    }
}

impl Draw {
    /// The draw of `vertices` and `instances`, each a start and an end:
    /// `None` when a known end leaves nothing to draw; direct when both ends
    /// are known, otherwise indirect, each end only known on the GPU written
    /// into its arguments as the end, clamped to its capacity, minus the
    /// start, 0 when the end is before the start. `indexed` when the draw
    /// reads an index buffer. An indirect draw starts at instance 0 on a GPU
    /// without `INDIRECT_FIRST_INSTANCE`: any other start is refused there.
    pub(crate) fn new(
        vertices: (u32, &CountData),
        instances: (u32, &CountData),
        indexed: bool,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Option<Self>> {
        let is_known_empty =
            |(start, end): (u32, &CountData)| end.known().is_some_and(|end| end <= start);
        if is_known_empty(vertices) || is_known_empty(instances) {
            return Ok(None);
        }
        if let (Some(vertex_end), Some(instance_end)) = (vertices.1.known(), instances.1.known()) {
            return Ok(Some(Draw::Direct {
                vertices: vertices.0..vertex_end,
                instances: instances.0..instance_end,
            }));
        }
        if instances.0 != 0
            && !(ctx.gpu.device.features()).contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
        {
            return Err(unsupported_error!(
                "drawing from instance {} up to a count only known on the GPU: this GPU draws such a range from instance 0 only",
                instances.0
            )
            .fix("start the instances at 0"));
        }
        let known_count = |(start, end): (u32, &CountData)| {
            end.known().map_or(0, |end| end.saturating_sub(start))
        };
        let capacity = |(_, end): (u32, &CountData)| match end {
            CountData::Known(_) => 0,
            CountData::OnGpu(count) => count.capacity(),
        };
        // Where each count, each start and each capacity sits in the
        // arguments: the capacities after the arguments a draw reads.
        let (arguments, vertex_slots, instance_slots) = if indexed {
            (
                vec![
                    known_count(vertices),
                    known_count(instances),
                    vertices.0,
                    0,
                    instances.0,
                    capacity(vertices),
                    capacity(instances),
                ],
                ArgumentSlots {
                    count: 0,
                    start: 2,
                    capacity: 5,
                },
                ArgumentSlots {
                    count: 1,
                    start: 4,
                    capacity: 6,
                },
            )
        } else {
            (
                vec![
                    known_count(vertices),
                    known_count(instances),
                    vertices.0,
                    instances.0,
                    capacity(vertices),
                    capacity(instances),
                ],
                ArgumentSlots {
                    count: 0,
                    start: 2,
                    capacity: 4,
                },
                ArgumentSlots {
                    count: 1,
                    start: 3,
                    capacity: 5,
                },
            )
        };
        let arguments = upload_indirect_arguments(&arguments, ctx)?;
        for ((_, end), slots) in [(vertices, vertex_slots), (instances, instance_slots)] {
            if let CountData::OnGpu(count) = end {
                complete_arguments(
                    ctx,
                    &("draw", slots),
                    || draw_arguments_wgsl(slots),
                    count,
                    &arguments,
                )?;
            }
        }
        Ok(Some(Draw::Indirect(arguments)))
    }
}

/// Where one range's count, start and capacity sit in a draw's arguments.
#[derive(Clone, Copy, Hash)]
struct ArgumentSlots {
    count: u32,
    start: u32,
    capacity: u32,
}

/// A buffer of `arguments`, which an indirect dispatch or draw reads and a
/// kernel completes; copied from, to read it back.
fn upload_indirect_arguments(
    arguments: &[u32],
    ctx: &mut FrameContext<'_>,
) -> Result<PooledBuffer> {
    ctx.upload_buffer(
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_SRC,
        bytemuck::cast_slice(arguments),
    )
}

/// Runs the one-invocation kernel `wgsl` writes, reading `count`, on `arguments`: its pipeline
/// built once per `shape`, what decides its shader, which `wgsl` is only called to write then.
fn complete_arguments(
    ctx: &mut FrameContext<'_>,
    shape: &impl Hash,
    wgsl: impl FnOnce() -> String,
    count: &GpuCount,
    arguments: &PooledBuffer,
) -> Result<()> {
    let kernel = ctx
        .store
        .memo(Key::of(&("indirect arguments", shape)), || {
            PerElementPipeline::new(
                ctx.gpu,
                "indirect arguments",
                wgsl(),
                &[StorageAccess::ReadOnly, StorageAccess::ReadWrite],
            )
        })?;
    kernel.dispatch(
        &[
            (count.buffer(), COUNT_SIZE_IN_BYTES),
            (arguments, arguments.size()),
        ],
        1,
        ctx,
    )
}

/// The kernel writing the workgroups of a dispatch counted on the GPU into
/// its arguments' first slot, its count clamped to the capacity in the
/// fourth - spread over rows of at most `spread_over` along y, into the
/// second slot, when it is given (`WorkgroupsPastLimit::SpreadOverY`).
fn dispatch_arguments_wgsl(workgroup_size: u32, spread_over: Option<u32>) -> String {
    let spread = match spread_over {
        Some(limit) => format!(
            "\n    arguments[1] = (workgroups + {limit}u - 1u) / {limit}u;\n    workgroups = min(workgroups, {limit}u);"
        ),
        None => String::new(),
    };
    format!(
        r"
@group(0) @binding(0) var<storage, read> count: u32;
@group(0) @binding(1) var<storage, read_write> arguments: array<u32>;

@compute @workgroup_size(1)
fn main() {{
    let invocations = min(count, arguments[3]);
    var workgroups = invocations / {workgroup_size}u + select(0u, 1u, invocations % {workgroup_size}u != 0u);{spread}
    arguments[0] = workgroups;
}}
"
    )
}

/// The kernel writing a draw's count, from its end counted on the GPU,
/// clamped to its capacity, and its start, both already in the arguments.
fn draw_arguments_wgsl(slots: ArgumentSlots) -> String {
    let ArgumentSlots {
        count: count_slot,
        start: start_slot,
        capacity: capacity_slot,
    } = slots;
    format!(
        r"
@group(0) @binding(0) var<storage, read> count: u32;
@group(0) @binding(1) var<storage, read_write> arguments: array<u32>;

@compute @workgroup_size(1)
fn main() {{
    let start = arguments[{start_slot}];
    arguments[{count_slot}] = max(min(count, arguments[{capacity_slot}]), start) - start;
}}
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::graph::in_frame;
    use slots::IntWidth;

    /// What `arguments` hold once the GPU completed them.
    fn read_back(arguments: PooledBuffer, ctx: &mut FrameContext<'_>) -> Vec<u32> {
        let size_in_bytes = arguments.size();
        BufferData::from_gpu(
            Key::of(&"arguments"),
            arguments,
            size_in_bytes,
            Encoding::Integer(IntWidth::U32),
        )
        .unwrap()
        .to_cpu(ctx)
        .unwrap()
        .elements::<u32>()
        .unwrap()
        .to_vec()
    }

    /// A count of `count` on the GPU, counting a buffer of `capacity`.
    fn on_gpu(count: u32, capacity: usize, ctx: &mut FrameContext<'_>) -> CountData {
        CountData::OnGpu(
            CountData::Known(count)
                .into_writable(ctx)
                .unwrap()
                .counting(capacity),
        )
    }

    /// Whole workgroups, the last one partial; none for a count of 0; a
    /// count past its capacity - an atomic appending past the buffer -
    /// clamped to it.
    #[test]
    fn an_indirect_dispatch_runs_whole_workgroups_of_its_count() {
        let runtime = Runtime::new_headless().unwrap();
        for (count, workgroups) in [(5, 2), (8, 2), (0, 0), (30, 3)] {
            // Its own store: the readback of each is kept under one key.
            let store = CacheStore::default();
            let arguments = in_frame(&runtime, &store, 1, |ctx| {
                let count = on_gpu(count, 12, ctx);
                let one = CountData::Known(1);
                let Some(Dispatch::Indirect(arguments)) = Dispatch::new(
                    [&count, &one, &one],
                    [4, 1, 1],
                    WorkgroupsPastLimit::Refused,
                    ctx,
                )
                .unwrap() else {
                    panic!("a count on the GPU dispatches directly");
                };
                read_back(arguments, ctx)
            });
            assert_eq!(arguments[..3], [workgroups, 1, 1], "a count of {count}");
        }
    }

    /// Past the GPU's limit per dimension, workgroups along x are spread over rows along y for a
    /// shader computing its index from them, and refused for any other.
    #[test]
    fn workgroups_past_the_limit_are_spread_over_rows_or_refused() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let limit = ctx.gpu.device.limits().max_compute_workgroups_per_dimension;
            let count = CountData::Known(2 * limit + 1);
            let one = CountData::Known(1);
            let spread = Dispatch::new(
                [&count, &one, &one],
                [1, 1, 1],
                WorkgroupsPastLimit::SpreadOverY,
                ctx,
            )
            .unwrap();
            assert!(matches!(spread, Some(Dispatch::Direct([x, 3, 1])) if x == limit));
            let refused = Dispatch::new(
                [&count, &one, &one],
                [1, 1, 1],
                WorkgroupsPastLimit::Refused,
                ctx,
            );
            assert!(refused.is_err());
        });
    }

    /// A count on the GPU past the limit spreads its workgroups over the rows it needs, its
    /// arguments written there.
    #[test]
    fn an_indirect_dispatch_spreads_its_workgroups_over_rows() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let (limit, arguments) = in_frame(&runtime, &store, 1, |ctx| {
            let limit = ctx.gpu.device.limits().max_compute_workgroups_per_dimension;
            let count = on_gpu(limit + 5, 3 * limit as usize, ctx);
            let one = CountData::Known(1);
            let Some(Dispatch::Indirect(arguments)) = Dispatch::new(
                [&count, &one, &one],
                [1, 1, 1],
                WorkgroupsPastLimit::SpreadOverY,
                ctx,
            )
            .unwrap() else {
                panic!("a count on the GPU dispatches directly");
            };
            (limit, read_back(arguments, ctx))
        });
        assert_eq!(arguments[..3], [limit, 2, 1]);
    }

    /// An indexed draw's index count from its end on the GPU, past its start
    /// and clamped to its capacity; the instances' from their known end.
    #[test]
    fn an_indexed_indirect_draw_counts_from_its_end_on_the_gpu() {
        let runtime = Runtime::new_headless().unwrap();
        for (end, index_count) in [(5, 4), (9, 5), (0, 0)] {
            let store = CacheStore::default();
            let arguments = in_frame(&runtime, &store, 1, |ctx| {
                let end = on_gpu(end, 6, ctx);
                let Some(Draw::Indirect(arguments)) =
                    Draw::new((1, &end), (0, &CountData::Known(3)), true, ctx).unwrap()
                else {
                    panic!("an end on the GPU draws directly");
                };
                read_back(arguments, ctx)
            });
            // `DrawIndexedIndirectArgs`: index count, instance count, first
            // index, base vertex, first instance.
            assert_eq!(arguments[..5], [index_count, 3, 1, 0, 0], "an end of {end}");
        }
    }

    /// A vertex end on the GPU, the instances' known.
    #[test]
    fn an_indirect_draw_counts_its_vertices_from_their_end_on_the_gpu() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let arguments = in_frame(&runtime, &store, 1, |ctx| {
            let end = on_gpu(7, 8, ctx);
            let Some(Draw::Indirect(arguments)) =
                Draw::new((2, &end), (0, &CountData::Known(1)), false, ctx).unwrap()
            else {
                panic!("an end on the GPU draws directly");
            };
            read_back(arguments, ctx)
        });
        // `DrawIndirectArgs`: vertex count, instance count, first vertex,
        // first instance.
        assert_eq!(arguments[..4], [5, 1, 2, 0]);
    }

    /// A known end at or before its start draws nothing, wherever the other
    /// end is.
    #[test]
    fn a_known_empty_range_draws_nothing() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let end = on_gpu(7, 8, ctx);
            assert!(
                Draw::new((0, &end), (2, &CountData::Known(2)), false, ctx)
                    .unwrap()
                    .is_none()
            );
        });
    }
}
