use crate::count_data::Dispatch;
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
    pub label: Option<String>,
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
    /// (`CountData::dispatch`): the shader bounds its invocations by that
    /// count, which it binds.
    pub invocation_count_x: InputPin<DtyCount>,
    /// Absent = 1, the identity for a 1D or 2D dispatch.
    pub invocation_count_y: Option<InputPin<DtyCount>>,
    pub invocation_count_z: Option<InputPin<DtyCount>>,
    /// The shader's `@workgroup_size`.
    pub workgroup_size: [u32; 3],
}

impl Execute for OpComputePass {
    /// Dispatches and returns the written resources, one per written binding.
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let pipeline_data = ctx.resolve(&self.pipeline)?;

        // The written bindings first: an op takes what it writes before it
        // resolves what it reads (`guidelines/runtime.md`).
        let (outputs, mut bound_resources) = self.take_written_bindings(ctx)?;
        if outputs.is_empty() {
            return Err(internal_error!(
                "ComputePass writes nothing - it needs at least one written storage binding"
            ));
        }
        for binding in &self.bindings {
            if !binding.access().is_write() {
                bound_resources.push((binding.location, binding.resolve_read(ctx)?));
            }
        }
        let bind_groups = create_bind_groups(
            ctx.shared.gpu,
            self.label.as_deref(),
            &pipeline_data.bind_group_layouts,
            &bound_resources,
        )?;

        let one = CountData::Known(1);
        let invocation_count_x = ctx.resolve(&self.invocation_count_x)?;
        let invocation_count_y = match &self.invocation_count_y {
            Some(pin) => ctx.resolve(pin)?,
            None => one.clone(),
        };
        let invocation_count_z = match &self.invocation_count_z {
            Some(pin) => ctx.resolve(pin)?,
            None => one,
        };
        let dispatch = CountData::dispatch(
            [
                &invocation_count_x,
                &invocation_count_y,
                &invocation_count_z,
            ],
            self.workgroup_size,
            &mut ctx.frame_context(),
        )?;

        {
            let mut compute_pass = ctx.shared.frame.begin_compute_pass(self.label.as_deref());
            compute_pass.set_pipeline(&pipeline_data.pipeline);
            for (group_index, bind_group) in &bind_groups {
                compute_pass.set_bind_group(*group_index, bind_group, &[]);
            }
            match &dispatch {
                Dispatch::Direct([x, y, z]) => compute_pass.dispatch_workgroups(*x, *y, *z),
                Dispatch::Indirect(arguments) => {
                    compute_pass.dispatch_workgroups_indirect(arguments, 0);
                }
            }
        }

        Ok(ExecuteOutcome::Ready(outputs))
    }
}

impl OpComputePass {
    /// The written bindings, each taken and made writable: the pass's outputs
    /// in binding order, and what each binds. A buffer counted by a written
    /// count is given that count as its length.
    #[expect(
        clippy::type_complexity,
        reason = "the outputs and the bound resources, returned together and read once"
    )]
    fn take_written_bindings(
        &self,
        ctx: &mut GpuContext,
    ) -> Result<(Vec<Data>, Vec<(BindingLocation, BoundResource)>)> {
        let mut outputs = Vec::new();
        let mut bound_resources = Vec::with_capacity(self.bindings.len());
        // The written buffers counted by a written count: their output's
        // index, and where the count is bound.
        let mut counted = Vec::new();
        let mut written_counts = Vec::new();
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
                        outputs.len(),
                        || binding.binding_doing(),
                        ctx,
                    )?;
                    outputs.push(Data::Image(image));
                    BoundResource::storage(texture)
                }
                BindingResource::StorageBuffer {
                    buffer,
                    element,
                    counted_by,
                    ..
                } => {
                    let key = ctx.output_key(outputs.len());
                    let buffer = ctx
                        .take(buffer)?
                        .into_writable(key, *element, &mut ctx.frame_context())
                        .with_context(|| binding.binding_doing())?;
                    let (bound_buffer, size_in_bytes) =
                        buffer.to_gpu_buffer(*element, &mut ctx.frame_context())?;
                    if let Some(location) = counted_by {
                        counted.push((outputs.len(), *location));
                    }
                    outputs.push(Data::Buffer(buffer));
                    BoundResource::StorageBuffer {
                        buffer: bound_buffer,
                        size_in_bytes,
                    }
                }
                BindingResource::Count { count, .. } => {
                    let count = ctx
                        .take(count)?
                        .into_writable(&mut ctx.frame_context())
                        .with_context(|| binding.binding_doing())?;
                    let bound = BoundResource::StorageBuffer {
                        buffer: count.buffer().clone(),
                        size_in_bytes: count.size_in_bytes(),
                    };
                    written_counts.push((binding.location, count.clone()));
                    outputs.push(Data::Count(CountData::OnGpu(count)));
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
        for (output_index, location) in counted {
            let count = written_counts
                .iter()
                .find(|(written, _)| *written == location)
                .map(|(_, count)| count.clone())
                .with_internal_context(|| {
                    format!(
                        "a written buffer is counted by group {}, binding {}, where the pass writes no count",
                        location.group_index, location.binding_index
                    )
                })?;
            let output = outputs
                .get_mut(output_index)
                .internal_context("a counted buffer out of the pass's outputs")?;
            let Data::Buffer(buffer) = std::mem::replace(output, Data::Count(CountData::Known(0)))
            else {
                return Err(internal_error!("a counted output is not a buffer"));
            };
            *output = Data::Buffer(buffer.counted_by(count)?);
        }
        Ok((outputs, bound_resources))
    }
}

impl OpTraits for OpComputePass {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
