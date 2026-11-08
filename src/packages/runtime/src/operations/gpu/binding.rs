use crate::prelude::*;

/// One resource a pass binds, at the `@group(N) @binding(M)` its shader
/// declares it. The shader-side name was resolved to these numbers at graph
/// build; the runtime binds positionally, no name matching. See
/// `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone, Hash)]
pub struct BindingDesc {
    pub group_index: u32,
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

impl BindingDesc {
    pub(crate) fn input(&self) -> OutputPinRef {
        match &self.resource {
            BindingResourceDesc::UniformBuffer(pin) => pin.from,
            BindingResourceDesc::Texture(pin) => pin.from,
            BindingResourceDesc::DepthTexture(pin) => pin.from,
            BindingResourceDesc::Sampler(pin) => pin.from,
        }
    }

    /// The resource, held as its pooled allocation: a bind group, like a
    /// view, does not keep an allocation out of reuse, so the pass holds it
    /// until it has recorded its commands.
    pub(crate) fn resolve(&self, ctx: &mut GpuContext) -> Result<BoundResource> {
        Ok(match &self.resource {
            BindingResourceDesc::UniformBuffer(pin) => BoundResource::Buffer(ctx.resolve(pin)?.buffer),
            BindingResourceDesc::Texture(pin) => BoundResource::Texture(ctx.resolve_image(pin)?),
            // Identical to `Texture` on purpose: the split exists for
            // graph-build validation, not for execution.
            BindingResourceDesc::DepthTexture(pin) => {
                BoundResource::Texture(ctx.resolve_image(pin)?)
            }
            BindingResourceDesc::Sampler(pin) => BoundResource::Sampler(ctx.resolve(pin)?),
        })
    }
}

/// A resource a pass binds, resolved.
pub(crate) enum BoundResource {
    Buffer(PooledBuffer),
    /// Sampled: bound through a view of its whole mip chain.
    Texture(PooledTexture),
    /// Written: storage bindings address a single mip level.
    StorageTexture(PooledTexture),
    Sampler(wgpu::Sampler),
}

/// One bind group per layout the pipeline was created with, each built over
/// the resources bound at its group index, at their baked binding numbers. An
/// empty group is a `None` layout and gets no bind group. Codegen verified the
/// resources cover each layout exactly. See
/// `121-Render Pass Bind Group Indices.md`.
pub(crate) fn create_bind_groups(
    gpu: &GpuDevice,
    label: Option<&str>,
    layouts: &[Option<wgpu::BindGroupLayout>],
    resources: &[(u32, u32, BoundResource)],
) -> Result<Vec<(u32, wgpu::BindGroup)>> {
    // The views outlive the entries that borrow them.
    let bound: Vec<(u32, u32, Bound)> = resources
        .iter()
        .map(|(group_index, binding, resource)| {
            let bound = match resource {
                BoundResource::Buffer(buffer) => Bound::Buffer(buffer),
                BoundResource::Texture(texture) => {
                    Bound::View(texture.create_view(&Default::default()))
                }
                BoundResource::StorageTexture(texture) => {
                    Bound::View(texture.create_view(&wgpu::TextureViewDescriptor {
                        base_mip_level: 0,
                        mip_level_count: Some(1),
                        ..Default::default()
                    }))
                }
                BoundResource::Sampler(sampler) => Bound::Sampler(sampler),
            };
            (*group_index, *binding, bound)
        })
        .collect();
    if let Some((group_index, binding, _)) = resources.iter().find(|(group_index, ..)| {
        !matches!(layouts.get(*group_index as usize), Some(Some(_)))
    }) {
        return Err(internal_error!(
            "a resource is bound at group {group_index}, binding {binding}, but the pipeline has no layout there"
        ));
    }
    gpu.catch_errors("create a bind group", || {
        layouts
            .iter()
            .enumerate()
            .filter_map(|(group_index, layout)| Some((group_index as u32, layout.as_ref()?)))
            .map(|(group_index, layout)| {
                let entries: Vec<wgpu::BindGroupEntry> = bound
                    .iter()
                    .filter(|(resource_group, ..)| *resource_group == group_index)
                    .map(|(_, binding, bound)| wgpu::BindGroupEntry {
                        binding: *binding,
                        resource: match bound {
                            Bound::Buffer(buffer) => buffer.as_entire_binding(),
                            Bound::View(view) => wgpu::BindingResource::TextureView(view),
                            Bound::Sampler(sampler) => wgpu::BindingResource::Sampler(sampler),
                        },
                    })
                    .collect();
                let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    layout,
                    entries: &entries,
                    label,
                });
                (group_index, bind_group)
            })
            .collect()
    })
}

/// A bound resource as a bind group entry reads it.
enum Bound<'a> {
    Buffer(&'a PooledBuffer),
    View(wgpu::TextureView),
    Sampler(&'a wgpu::Sampler),
}
