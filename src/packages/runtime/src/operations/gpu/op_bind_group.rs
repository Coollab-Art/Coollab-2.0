use crate::prelude::*;

/// The shader-side name was resolved to `binding` at graph build; the runtime
/// binds positionally, no name matching. See `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone)]
pub struct BindGroupEntryDesc {
    pub binding: u32,
    pub resource: BindingResourceDesc,
}

/// The source of the concrete GPU object a binding needs. Every resource flows
/// through a pin - a sampler's config is an `InterpolationFilter` enum value,
/// fed by a constant (or any future producer).
#[derive(Debug, Clone)]
pub enum BindingResourceDesc {
    UniformBuffer(InputPin<DtyUniformBuffer>),
    Texture(InputPin<DtyImage>),
    Sampler(InputPin<DtyInterpolationFilter>),
}

/// Builds a `wgpu::BindGroup` against the layout arriving through the `layout`
/// pin (the same layout object the pipeline linked against - shared by
/// identity), resolving each entry's producer and binding it at the entry's
/// baked binding number. Name->binding resolution and kind validation happened
/// at graph build (lowering `IrnBindGroup`); none here. The group flows out as
/// `Data::BindGroup` for `OpRenderPass` to set. See
/// `115-Bind Groups and Layouts as IR Nodes.md` and
/// `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone)]
pub struct OpBindGroupDesc {
    pub label: Option<String>,
    pub layout: InputPin<DtyBindGroupLayout>,
    pub entries: Vec<BindGroupEntryDesc>,
}

impl OpBindGroupDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.layout.from];
        for entry in &self.entries {
            match &entry.resource {
                BindingResourceDesc::UniformBuffer(pin) => inputs.push(pin.from),
                BindingResourceDesc::Texture(pin) => inputs.push(pin.from),
                BindingResourceDesc::Sampler(pin) => inputs.push(pin.from),
            }
        }
        inputs
    }
}

pub type OpBindGroup = OpBindGroupDesc;

impl Operation for OpBindGroup {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("BindGroup")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let layout = ctx.resolve_bind_group_layout(self.layout.from)?;

        // Phase 1: resolve every binding's resource into owned values that outlive
        // the bind-group entries (textures need &mut ctx for lazy CPU->GPU conversion).
        enum Resolved {
            UniformBuffer(wgpu::Buffer),
            Texture(wgpu::TextureView),
            Sampler(Arc<wgpu::Sampler>),
        }
        let mut resolved: Vec<(u32, Resolved)> = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            let resource = match &entry.resource {
                BindingResourceDesc::UniformBuffer(pin) => {
                    Resolved::UniformBuffer(ctx.resolve_uniform_buffer(pin.from)?)
                }
                BindingResourceDesc::Texture(pin) => {
                    let texture = ctx.resolve_image(pin.from)?;
                    Resolved::Texture(texture.create_view(&wgpu::TextureViewDescriptor::default()))
                }
                BindingResourceDesc::Sampler(pin) => {
                    let filter: InterpolationFilter = ctx.resolve_enum(pin.from)?;
                    Resolved::Sampler(
                        ctx.sampler_cache
                            .get_or_create(&ctx.wgpu.device, filter.to_wgpu()),
                    )
                }
            };
            resolved.push((entry.binding, resource));
        }

        // Phase 2: build the wgpu entries at their baked binding numbers.
        let bind_group_entries: Vec<wgpu::BindGroupEntry> = resolved
            .iter()
            .map(|(binding, resource)| wgpu::BindGroupEntry {
                binding: *binding,
                resource: match resource {
                    Resolved::UniformBuffer(buffer) => buffer.as_entire_binding(),
                    Resolved::Texture(view) => wgpu::BindingResource::TextureView(view),
                    Resolved::Sampler(sampler) => wgpu::BindingResource::Sampler(sampler),
                },
            })
            .collect();

        let bind_group = ctx
            .wgpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &layout,
                entries: &bind_group_entries,
                label: self.label.as_deref(),
            });

        Ok(vec![Data::BindGroup(BindGroupData { bind_group })])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
