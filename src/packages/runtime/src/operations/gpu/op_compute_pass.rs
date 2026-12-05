use crate::count_data::GpuCount;
use crate::gpu::dispatch::Dispatch;
use crate::operations::gpu::{BoundResource, create_bind_groups, writable_texture};
use crate::prelude::*;

/// Dispatches one compute shader. Every resource it binds arrives on a pin,
/// and it builds its bind groups when it runs, on the pipeline's layouts
/// (codegen verified the bindings cover each exactly). A binding the shader
/// writes consumes its resource and outputs the next version of it: in place
/// when the pass holds it alone, written into a copy otherwise. See
/// `225-Ownership and In-Place Writes.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpComputePass {
    pub pipeline: InputPin<DtyComputePipeline>,
    /// Every resource the shader binds, each at its `@group(N) @binding(M)`.
    /// The written ones, in this order, are the pass's outputs - the order
    /// `output_pin_specs` uses on the compiler side, which cannot see this
    /// file.
    #[input_pins]
    pub bindings: Vec<Binding>,
    /// How many invocations to run, not workgroups: the pass divides by
    /// `workgroup_size`. A count only known on the GPU dispatches
    /// indirectly, its workgroups written there by a one-invocation kernel
    /// (`Dispatch::new`): the dispatch rounds up to whole workgroups, so the
    /// shader must bound its invocations by that count, which it binds to
    /// read - never by `arrayLength`, a capacity.
    pub invocation_count_x: InputPin<DtyCount>,
    /// Absent = 1, the identity for a 1D or 2D dispatch.
    pub invocation_count_y: Option<InputPin<DtyCount>>,
    pub invocation_count_z: Option<InputPin<DtyCount>>,
    /// The shader's `@workgroup_size`.
    pub workgroup_size: [u32; 3],
    pub workgroups_past_limit: WorkgroupsPastLimit,
}

/// What a dispatch does with more workgroups along x than the GPU runs per dimension
/// (`max_compute_workgroups_per_dimension`, 65535 at least). See
/// `322-Dispatch Past the Workgroup Limit.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum WorkgroupsPastLimit {
    /// Refuses them: the shader reads its invocation's x alone.
    Refused,
    /// Spreads them over rows along y, as many as they need, for a shader dispatching no y of its
    /// own: it computes its invocation's index as
    /// `id.x + id.y * num_workgroups.x * workgroup_size.x`, and bounds it by its count, which the
    /// last row runs past.
    SpreadOverY,
}

impl Execute for OpComputePass {
    /// Dispatches, unless a count of 0 leaves nothing to run, and returns
    /// the written resources, one per written binding.
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        if !self
            .bindings
            .iter()
            .any(|binding| binding.access().is_write())
        {
            return Err(internal_error!(
                "ComputePass writes nothing - it needs at least one written storage binding"
            ));
        }
        // The dispatch before the written bindings are made writable, so a
        // pass running nothing copies nothing: its written bindings pass on
        // as they arrived. Its counts are no views, and are dropped once it
        // is built, so a count the pass also writes is not held twice.
        let Some(dispatch) = self.dispatch(ctx)? else {
            return Ok(ExecuteOutcome::Ready(self.take_written_unchanged(ctx)?));
        };
        let label = Some(ctx.op_label()?);
        let pipeline_data = ctx.resolve(&self.pipeline)?;

        // The written bindings first: an op takes what it writes before it
        // resolves what it reads (`guidelines/runtime.md`).
        let (written, mut bound_resources) = self.take_written_bindings(ctx)?;
        let mut read = Vec::new();
        for binding in &self.bindings {
            if !binding.access().is_write() {
                bound_resources.push((binding.location, binding.resolve_read(ctx)?));
                if let Some(resource) = read_resource(binding, ctx)? {
                    read.push((binding.location, resource));
                }
            }
        }
        let outputs = outputs_of(written, &read)?;

        let bind_groups = create_bind_groups(
            ctx.shared.gpu,
            label,
            &pipeline_data.bind_group_layouts,
            &bound_resources,
        )?;
        {
            let mut compute_pass = ctx.shared.frame.begin_compute_pass(label);
            compute_pass.set_pipeline(&pipeline_data.pipeline);
            for (group_index, bind_group) in &bind_groups {
                compute_pass.set_bind_group(*group_index, bind_group, &[]);
            }
            dispatch.record(&mut compute_pass);
        }

        Ok(ExecuteOutcome::Ready(outputs))
    }
}

impl OpComputePass {
    /// The dispatch of the pass's invocation counts: `None` when one of 0
    /// leaves nothing to run.
    fn dispatch(&self, ctx: &mut GpuContext) -> Result<Option<Dispatch>> {
        let one = CountData::Known(1);
        let invocation_count_x = ctx.resolve(&self.invocation_count_x)?;
        if let CountData::OnGpu(count) = &invocation_count_x {
            self.verify_bounded_by(count, ctx)?;
        }
        let invocation_count_y = match &self.invocation_count_y {
            Some(pin) => ctx.resolve(pin)?,
            None => one.clone(),
        };
        let invocation_count_z = match &self.invocation_count_z {
            Some(pin) => ctx.resolve(pin)?,
            None => one,
        };
        Dispatch::new(
            [
                &invocation_count_x,
                &invocation_count_y,
                &invocation_count_z,
            ],
            self.workgroup_size,
            self.workgroups_past_limit,
            &mut ctx.frame_context(),
        )
    }

    /// The written bindings, each taken and output as it arrived, in
    /// binding order: what a pass running nothing outputs.
    fn take_written_unchanged(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let mut outputs = Vec::new();
        for binding in &self.bindings {
            if !binding.access().is_write() {
                continue;
            }
            outputs.push(match &binding.resource {
                BindingResource::StorageTexture { image, .. } => Data::Image(ctx.take(image)?),
                BindingResource::StorageBuffer { buffer, .. } => Data::Buffer(ctx.take(buffer)?),
                BindingResource::Count { count, .. } => Data::Count(ctx.take(count)?),
                BindingResource::UniformBuffer(_)
                | BindingResource::Texture(_)
                | BindingResource::DepthTexture(_)
                | BindingResource::Sampler(_) => {
                    return Err(internal_error!(
                        "only a storage binding can be written, not {:?}",
                        binding.resource
                    ));
                }
            });
        }
        Ok(outputs)
    }

    /// The written bindings, each taken and made writable: what each outputs
    /// before the counts give the buffers they count their length
    /// (`outputs_of`), in binding order, and what each binds.
    #[expect(
        clippy::type_complexity,
        reason = "the outputs and the bound resources, returned together and read once"
    )]
    fn take_written_bindings(
        &self,
        ctx: &mut GpuContext,
    ) -> Result<(Vec<Written>, Vec<(BindingLocation, BoundResource)>)> {
        let mut written = Vec::new();
        let mut bound_resources = Vec::with_capacity(self.bindings.len());
        for binding in &self.bindings {
            let BindingAccess::Write(mode) = binding.access() else {
                continue;
            };
            let bound = match &binding.resource {
                BindingResource::StorageTexture { image, format, .. } => {
                    let image = ctx.take(image)?;
                    let (image, texture) = writable_texture(
                        image,
                        mode,
                        wgpu::TextureUsages::STORAGE_BINDING,
                        *format,
                        written.len(),
                        || binding.binding_doing(),
                        ctx,
                    )?;
                    written.push(Written::Image(image));
                    BoundResource::storage(texture)
                }
                BindingResource::StorageBuffer {
                    buffer,
                    element,
                    counted_by,
                    length_read,
                    ..
                } => {
                    let key = ctx.output_key(written.len());
                    let mut buffer = ctx
                        .take(buffer)?
                        .into_writable(key, *element, &mut ctx.frame_context())
                        .with_context(|| binding.binding_doing())?;
                    // Its count from here is the one it is counted by; the
                    // one it held would be a second holder of it, forcing
                    // its copy when the pass writes it, bound after it.
                    if counted_by.is_some() {
                        buffer = buffer.uncounted();
                    }
                    let bound = BoundResource::storage_buffer(
                        &buffer,
                        *element,
                        *length_read,
                        &mut ctx.frame_context(),
                    )
                    .with_context(|| binding.binding_doing())?;
                    written.push(Written::Buffer(binding.location, buffer, *counted_by));
                    bound
                }
                BindingResource::Count {
                    count, bounded_by, ..
                } => {
                    let count = ctx
                        .take(count)?
                        .into_writable(&mut ctx.frame_context())
                        .with_context(|| binding.binding_doing())?;
                    let bound = BoundResource::StorageBuffer {
                        buffer: count.buffer().clone(),
                        size_in_bytes: size_of::<u32>() as u64,
                        misread_length: false,
                    };
                    written.push(Written::Count {
                        location: binding.location,
                        count,
                        bounded_by: *bounded_by,
                    });
                    bound
                }
                BindingResource::UniformBuffer(_)
                | BindingResource::Texture(_)
                | BindingResource::DepthTexture(_)
                | BindingResource::Sampler(_) => {
                    return Err(internal_error!(
                        "only a storage binding can be written, not {:?}",
                        binding.resource
                    ));
                }
            };
            bound_resources.push((binding.location, bound));
        }
        Ok((written, bound_resources))
    }

    /// Errs unless a binding the shader reads binds `count`, the count of
    /// invocations it is dispatched by on the GPU: the dispatch rounds up to
    /// whole workgroups, and only that count tells the shader where the
    /// invocations past it start.
    fn verify_bounded_by(&self, count: &GpuCount, ctx: &GpuContext) -> Result<()> {
        for binding in &self.bindings {
            if let BindingResource::Count {
                count: bound,
                access: BindingAccess::Read,
                ..
            } = &binding.resource
                && let CountData::OnGpu(bound) = ctx.resolve(bound)?
                && **bound.buffer() == **count.buffer()
            {
                return Ok(());
            }
        }
        Err(internal_error!(
            "a compute pass is dispatched by a count only known on the GPU, which none of its bindings reads: its invocations past the count would run"
        ))
    }
}

/// What a written binding outputs, before the counts give the buffers they
/// count their length.
enum Written {
    Image(ImageData),
    /// A buffer at its location, counted by the count at that location, if
    /// any.
    Buffer(BindingLocation, BufferData, Option<BindingLocation>),
    /// A count, which the buffer at `bounded_by`, if any, bounds besides the
    /// buffers it counts.
    Count {
        location: BindingLocation,
        count: GpuCount,
        bounded_by: Option<BindingLocation>,
    },
}

/// What a read binding gives the written ones.
enum ReadResource {
    /// A buffer's, which may bound a written count.
    Capacity(usize),
    /// A count, which may count a written buffer.
    Count(CountData),
}

/// What `binding`, which the pass reads, gives the written bindings; `None`
/// for a binding neither a buffer nor a count.
fn read_resource(binding: &Binding, ctx: &GpuContext) -> Result<Option<ReadResource>> {
    Ok(match &binding.resource {
        BindingResource::StorageBuffer { buffer, .. } => {
            Some(ReadResource::Capacity(ctx.resolve(buffer)?.capacity()))
        }
        BindingResource::Count { count, .. } => Some(ReadResource::Count(ctx.resolve(count)?)),
        BindingResource::UniformBuffer(_)
        | BindingResource::Texture(_)
        | BindingResource::DepthTexture(_)
        | BindingResource::Sampler(_)
        | BindingResource::StorageTexture { .. } => None,
    })
}

/// The pass's outputs, from what its written bindings output and what its
/// read bindings give (`read`): each written count counts at most the least
/// of the capacities of the buffers it counts and of the buffer bounding it -
/// a count bounded by none bounds nothing - and each written buffer counted
/// by a count, written or read, holds that count's elements.
fn outputs_of(
    written: Vec<Written>,
    read: &[(BindingLocation, ReadResource)],
) -> Result<Vec<Data>> {
    let capacity_at = |location: BindingLocation| -> Result<usize> {
        let written_capacity = (written.iter()).find_map(|written| match written {
            Written::Buffer(at, buffer, _) if *at == location => Some(buffer.capacity()),
            Written::Image(_) | Written::Buffer(..) | Written::Count { .. } => None,
        });
        let read_capacity = || {
            (read.iter()).find_map(|(at, resource)| match resource {
                ReadResource::Capacity(capacity) if *at == location => Some(*capacity),
                ReadResource::Capacity(_) | ReadResource::Count(_) => None,
            })
        };
        written_capacity.or_else(read_capacity).with_internal_context(|| {
            format!(
                "a written count is bounded by group {}, binding {}, where the pass binds no buffer",
                location.group_index, location.binding_index
            )
        })
    };
    let mut counts: Vec<(BindingLocation, CountData)> = Vec::new();
    for written_count in &written {
        let Written::Count {
            location,
            count,
            bounded_by,
        } = written_count
        else {
            continue;
        };
        let counted = (written.iter()).filter_map(|written| match written {
            Written::Buffer(_, buffer, Some(counted_by)) if counted_by == location => {
                Some(buffer.capacity())
            }
            Written::Image(_) | Written::Buffer(..) | Written::Count { .. } => None,
        });
        let bound = bounded_by.map(capacity_at).transpose()?;
        let count = match counted.chain(bound).min() {
            Some(capacity) => count.clone().unbounded().counting(capacity),
            None => count.clone().unbounded(),
        };
        counts.push((*location, CountData::OnGpu(count)));
    }
    for (location, resource) in read {
        if let ReadResource::Count(count) = resource {
            counts.push((*location, count.clone()));
        }
    }
    let count_at = |location: BindingLocation| {
        (counts.iter())
            .find(|(at, _)| *at == location)
            .map(|(_, count)| count.clone())
            .with_internal_context(|| {
                format!(
                    "a written buffer is counted by group {}, binding {}, where the pass binds no count",
                    location.group_index, location.binding_index
                )
            })
    };
    (written.into_iter())
        .map(|written| {
            Ok(match written {
                Written::Image(image) => Data::Image(image),
                Written::Buffer(_, buffer, None) => Data::Buffer(buffer),
                Written::Buffer(_, buffer, Some(counted_by)) => {
                    Data::Buffer(match count_at(counted_by)? {
                        CountData::OnGpu(count) => buffer.counted_by(count)?,
                        CountData::Known(count) => {
                            buffer.first_elements(buffer.key(), count as usize)?
                        }
                    })
                }
                Written::Count { location, .. } => Data::Count(count_at(location)?),
            })
        })
        .collect()
}

impl OpTraits for OpComputePass {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
