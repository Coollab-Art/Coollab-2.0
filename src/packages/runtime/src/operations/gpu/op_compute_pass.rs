use crate::operations::gpu::{BoundResource, create_bind_groups};
use crate::prelude::*;

/// Dispatches one compute shader. Every resource it binds arrives on a pin,
/// and it builds its bind groups when it runs, on the pipeline's layouts
/// (codegen verified the bindings cover each exactly). A binding the shader
/// writes consumes its resource and outputs the next version of it: in place
/// when the pass holds it alone, written into a copy otherwise. See
/// `225-Ownership and In-Place Writes.md`.
#[derive(Debug, Clone, Hash)]
pub struct OpComputePass {
    pub label: Option<String>,
    pub pipeline: InputPin<DtyComputePipeline>,
    /// Every resource the shader binds, each at its `@group(N) @binding(M)`.
    /// The written ones, in this order, are the pass's outputs - the order
    /// `output_pin_specs` uses on the compiler side, which cannot see this
    /// file.
    pub bindings: Vec<BindingDesc>,
    pub workgroup_count_x: InputPin<DtyInt>,
    /// Absent = 1, the identity for a 1D or 2D dispatch.
    pub workgroup_count_y: Option<InputPin<DtyInt>>,
    pub workgroup_count_z: Option<InputPin<DtyInt>>,
}

impl OpComputePass {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.pipeline.from];
        inputs.extend(self.bindings.iter().map(BindingDesc::input));
        inputs.push(self.workgroup_count_x.from);
        if let Some(pin) = &self.workgroup_count_y {
            inputs.push(pin.from);
        }
        if let Some(pin) = &self.workgroup_count_z {
            inputs.push(pin.from);
        }
        inputs
    }

    /// Dispatches and returns the written resources, one per written binding.
    fn dispatch(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let pipeline_data = ctx.resolve(&self.pipeline)?;

        // The written bindings first: an op takes what it writes before it
        // resolves what it reads (`guidelines/runtime.md`).
        let mut outputs = Vec::new();
        let mut bound_resources = Vec::with_capacity(self.bindings.len());
        for binding in &self.bindings {
            let bound = match &binding.resource {
                BindingResourceDesc::StorageTexture {
                    image,
                    format,
                    access: BindingAccess::Write,
                } => {
                    let key = ctx.output_key(outputs.len());
                    let image = ctx.take(image)?.into_writable(
                        key,
                        WriteMode::Update,
                        TextureUse {
                            usage: wgpu::TextureUsages::STORAGE_BINDING,
                            format: *format,
                        },
                        &mut ctx.texture_context(),
                    )?;
                    let texture = image.as_gpu_texture(&mut ctx.texture_context())?;
                    outputs.push(Data::Image(image));
                    BoundResource::StorageTexture(texture)
                }
                BindingResourceDesc::StorageBuffer {
                    buffer,
                    access: BindingAccess::Write,
                } => {
                    let buffer = ctx.take(buffer)?.into_writable(&mut ctx.texture_context())?;
                    outputs.push(Data::StorageBuffer(buffer.clone()));
                    BoundResource::StorageBuffer(buffer)
                }
                _ => continue,
            };
            bound_resources.push((binding.group_index, binding.binding, bound));
        }
        if outputs.is_empty() {
            return Err(internal_error!(
                "ComputePass writes nothing - it needs at least one written storage binding"
            ));
        }
        for binding in &self.bindings {
            if binding.access() == BindingAccess::Read {
                bound_resources.push((
                    binding.group_index,
                    binding.binding,
                    binding.resolve_read(ctx)?,
                ));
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
            let encoder = ctx.shared.frame.encoder();
            let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: self.label.as_deref(),
                timestamp_writes: None,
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

        // Mipmaps so downstream passes that sample the written images get
        // proper filtering.
        for output in &outputs {
            if let Data::Image(image) = output {
                let texture = image.as_gpu_texture(&mut ctx.texture_context())?;
                ctx.generate_mipmaps(&texture);
            }
        }

        Ok(outputs)
    }
}

impl Execute for OpComputePass {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("ComputePass")
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        self.dispatch(ctx)
    }
}
