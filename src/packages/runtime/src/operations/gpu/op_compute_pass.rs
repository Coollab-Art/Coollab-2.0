use crate::operations::gpu::{
    BoundResource, create_bind_groups, regenerate_mipmaps, writable_texture,
};
use crate::op_profiler::PassTimestamps;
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
    pub workgroup_count_x: InputPin<DtyInt>,
    /// Absent = 1, the identity for a 1D or 2D dispatch.
    pub workgroup_count_y: Option<InputPin<DtyInt>>,
    pub workgroup_count_z: Option<InputPin<DtyInt>>,
}

impl Execute for OpComputePass {
    /// Dispatches and returns the written resources, one per written binding.
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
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

        let workgroup_count_x = ctx.resolve_count(&self.workgroup_count_x, "workgroup_count_x")?;
        let workgroup_count_y = ctx
            .resolve_optional_count(&self.workgroup_count_y, "workgroup_count_y")?
            .unwrap_or(1);
        let workgroup_count_z = ctx
            .resolve_optional_count(&self.workgroup_count_z, "workgroup_count_z")?
            .unwrap_or(1);

        {
            let timestamps = ctx.shared.frame.pass_timestamps();
            let encoder = ctx.shared.frame.encoder();
            let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: self.label.as_deref(),
                timestamp_writes: timestamps.as_ref().map(PassTimestamps::compute),
            });
            compute_pass.set_pipeline(&pipeline_data.pipeline);
            for (group_index, bind_group) in &bind_groups {
                compute_pass.set_bind_group(*group_index, bind_group, &[]);
            }
            compute_pass.dispatch_workgroups(
                workgroup_count_x,
                workgroup_count_y,
                workgroup_count_z,
            );
        }

        let written_images = outputs.iter().filter_map(|output| match output {
            Data::Image(image) => Some(image),
            _ => None,
        });
        regenerate_mipmaps(written_images, ctx)?;

        Ok(OpOutput::Ready(outputs))
    }
}

impl OpComputePass {
    /// The written bindings, each taken and made writable: the pass's outputs
    /// in binding order, and what each binds.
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
                        || {
                            format!(
                                "writing the storage texture at group {}, binding {}",
                                binding.location.group_index, binding.location.binding_index
                            )
                        },
                        ctx,
                    )?;
                    outputs.push(Data::Image(image));
                    BoundResource::storage(texture)
                }
                BindingResource::StorageBuffer { buffer, .. } => {
                    let buffer = ctx.take(buffer)?.into_writable(&mut ctx.frame_context())?;
                    outputs.push(Data::StorageBuffer(buffer.clone()));
                    BoundResource::StorageBuffer(buffer)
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
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
