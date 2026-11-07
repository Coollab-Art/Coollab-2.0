use crate::prelude::*;

/// The shader-side name was resolved to `binding` at graph build; the runtime
/// binds positionally, no name matching. See `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone, Hash)]
pub struct BindGroupEntryDesc {
    pub binding: u32,
    pub resource: BindingResourceDesc,
}

#[derive(Debug, Clone, Hash)]
pub enum BindingResourceDesc {
    UniformBuffer(InputPin<DtyUniformBuffer>),
    Texture(InputPin<DtyImage>),
    DepthTexture(InputPin<DtyDepth>),
    Sampler(InputPin<DtySampler>),
}

/// Builds a `wgpu::BindGroup` against the layout arriving through the `layout`
/// pin (the same layout object the pipeline linked against - shared by
/// identity), resolving each entry's producer and binding it at the entry's
/// baked binding number. Name->binding resolution happened at graph build and
/// kind/coverage validation at codegen; none here. The group flows out as
/// `Data::BindGroup` for `OpRenderPass` to set. See
/// `115-Bind Groups and Layouts as IR Nodes.md`,
/// `114-Positional Runtime Bind Groups.md` and
/// `149-Bind Group Slots on Pins.md`.
#[derive(Debug, Clone, Hash)]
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
                BindingResourceDesc::DepthTexture(pin) => inputs.push(pin.from),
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
        let layout = ctx.resolve(&self.layout)?.layout;

        // Phase 1: resolve every binding's resource into owned values that outlive
        // the bind-group entries (textures need &mut ctx for lazy CPU->GPU conversion).
        enum Resolved {
            UniformBuffer(PooledBuffer),
            Texture(wgpu::TextureView),
            Sampler(wgpu::Sampler),
        }
        let mut resolved: Vec<(u32, Resolved)> = Vec::with_capacity(self.entries.len());
        let mut bound_textures = Vec::new();
        for entry in &self.entries {
            let resource = match &entry.resource {
                BindingResourceDesc::UniformBuffer(pin) => {
                    Resolved::UniformBuffer(ctx.resolve(pin)?.buffer)
                }
                BindingResourceDesc::Texture(pin) => {
                    let texture = ctx.resolve_image(pin)?;
                    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                    bound_textures.push(texture);
                    Resolved::Texture(view)
                }
                // Identical to `Texture` on purpose: the split exists for
                // graph-build validation, not for execution.
                BindingResourceDesc::DepthTexture(pin) => {
                    let texture = ctx.resolve_image(pin)?;
                    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                    bound_textures.push(texture);
                    Resolved::Texture(view)
                }
                BindingResourceDesc::Sampler(pin) => Resolved::Sampler(ctx.resolve(pin)?),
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
            .shared
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &layout,
                entries: &bind_group_entries,
                label: self.label.as_deref(),
            });

        let bound_buffers = resolved
            .into_iter()
            .filter_map(|(_, resource)| match resource {
                Resolved::UniformBuffer(buffer) => Some(buffer),
                Resolved::Texture(_) | Resolved::Sampler(_) => None,
            })
            .collect();
        Ok(vec![Data::BindGroup(BindGroupData {
            bind_group,
            bound_textures,
            bound_buffers,
        })])
    }
}
