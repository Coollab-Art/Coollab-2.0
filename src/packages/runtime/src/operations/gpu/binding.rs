use crate::prelude::*;

/// Where a binding sits in a shader's interface: its `@group(N) @binding(M)`.
/// A struct rather than two `u32`s, which a call site could silently swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BindingLocation {
    pub group_index: u32,
    pub binding_index: u32,
}

/// One resource a pass binds, at the location its shader declares it. The
/// shader-side name was resolved to these numbers at graph build; the runtime
/// binds positionally, no name matching. See
/// `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone, Hash)]
pub struct BindingDesc {
    pub location: BindingLocation,
    pub resource: BindingResourceDesc,
}

#[derive(Debug, Clone, Hash)]
pub enum BindingResourceDesc {
    UniformBuffer(InputPin<DtyUniformBuffer>),
    Texture(InputPin<DtyImage>),
    DepthTexture(InputPin<DtyDepth>),
    Sampler(InputPin<DtySampler>),
    /// `format` is the one the shader declares: an image of another format
    /// is bound through a converted copy.
    StorageTexture {
        image: InputPin<DtyImage>,
        format: wgpu::TextureFormat,
        access: BindingAccess,
    },
    /// Never `Write(Overwrite)`: WGSL has no write-only storage buffer.
    StorageBuffer {
        buffer: InputPin<DtyStorageBuffer>,
        access: BindingAccess,
    },
}

/// Whether the shader writes a storage binding. A written one is a version
/// of its resource the pass consumes, and the next version is one of the
/// pass's outputs; its `WriteMode` says whether the pass reads what was there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BindingAccess {
    Read,
    Write(WriteMode),
}

impl BindingAccess {
    /// What a binding of type `ty` declares. A written one is
    /// `Write(Update)`: WGSL's write-only keeps the texels it does not write,
    /// so only whoever knows the content is dead says `Overwrite`.
    pub fn of(ty: &wgpu::BindingType) -> Self {
        match ty {
            wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::ReadOnly,
                ..
            }
            | wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                ..
            } => BindingAccess::Read,
            wgpu::BindingType::StorageTexture { .. }
            | wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                ..
            } => BindingAccess::Write(WriteMode::Update),
            _ => BindingAccess::Read,
        }
    }

    pub fn is_write(self) -> bool {
        matches!(self, BindingAccess::Write(_))
    }
}

impl BindingDesc {
    pub(crate) fn source(&self) -> OutputPinRef {
        match &self.resource {
            BindingResourceDesc::UniformBuffer(pin) => pin.from,
            BindingResourceDesc::Texture(pin) => pin.from,
            BindingResourceDesc::DepthTexture(pin) => pin.from,
            BindingResourceDesc::Sampler(pin) => pin.from,
            BindingResourceDesc::StorageTexture { image, .. } => image.from,
            BindingResourceDesc::StorageBuffer { buffer, .. } => buffer.from,
        }
    }

    pub fn access(&self) -> BindingAccess {
        match &self.resource {
            BindingResourceDesc::UniformBuffer(_)
            | BindingResourceDesc::Texture(_)
            | BindingResourceDesc::DepthTexture(_)
            | BindingResourceDesc::Sampler(_) => BindingAccess::Read,
            BindingResourceDesc::StorageTexture { access, .. }
            | BindingResourceDesc::StorageBuffer { access, .. } => *access,
        }
    }

    /// A binding the shader only reads, held as its pooled allocation: a bind
    /// group, like a view, does not keep an allocation out of reuse, so the
    /// pass holds it until it has recorded its commands.
    pub(crate) fn resolve_read(&self, ctx: &mut GpuContext) -> Result<BoundResource> {
        Ok(match &self.resource {
            BindingResourceDesc::UniformBuffer(pin) => {
                BoundResource::UniformBuffer(ctx.resolve(pin)?.buffer)
            }
            BindingResourceDesc::Texture(pin) => BoundResource::sampled(ctx.resolve_image(pin)?),
            // Identical to `Texture` on purpose: the split exists for
            // graph-build validation, not for execution.
            BindingResourceDesc::DepthTexture(pin) => {
                BoundResource::sampled(ctx.resolve_image(pin)?)
            }
            BindingResourceDesc::Sampler(pin) => BoundResource::Sampler(ctx.resolve(pin)?),
            BindingResourceDesc::StorageTexture {
                image,
                format,
                access: BindingAccess::Read,
            } => {
                let image = ctx.resolve(image)?;
                let required = TextureRequirement {
                    usage: wgpu::TextureUsages::STORAGE_BINDING,
                    format: *format,
                };
                warn_if_narrowing(ctx, &image, *format, || {
                    format!(
                        "binding the storage texture at group {}, binding {}",
                        self.location.group_index, self.location.binding_index
                    )
                });
                BoundResource::storage(image.texture_for_use(required, &mut ctx.texture_context())?)
            }
            BindingResourceDesc::StorageBuffer {
                buffer,
                access: BindingAccess::Read,
            } => BoundResource::StorageBuffer(ctx.resolve(buffer)?),
            BindingResourceDesc::StorageTexture {
                access: BindingAccess::Write(_),
                ..
            }
            | BindingResourceDesc::StorageBuffer {
                access: BindingAccess::Write(_),
                ..
            } => {
                return Err(internal_error!(
                    "a written binding is taken by its pass, never resolved"
                ));
            }
        })
    }
}

/// A resource a pass binds, resolved.
pub(crate) enum BoundResource {
    UniformBuffer(PooledBuffer),
    /// Bound as its `size_in_bytes`, not the whole pooled buffer.
    StorageBuffer(StorageBufferData),
    Texture {
        /// Never read, only held: the view does not keep it out of reuse.
        _texture: PooledTexture,
        view: wgpu::TextureView,
    },
    Sampler(wgpu::Sampler),
}

impl BoundResource {
    /// Through a view of its whole mip chain.
    pub(crate) fn sampled(texture: PooledTexture) -> Self {
        let view = texture.create_view(&Default::default());
        BoundResource::Texture {
            _texture: texture,
            view,
        }
    }

    /// Through a view of mip 0: a storage binding addresses a single level.
    pub(crate) fn storage(texture: PooledTexture) -> Self {
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });
        BoundResource::Texture {
            _texture: texture,
            view,
        }
    }
}

/// One bind group per layout the pipeline was created with, each built over
/// the resources bound at its group index. An empty group is a `None` layout
/// and gets no bind group. Errs on a resource at a group with no layout. See
/// `121-Render Pass Bind Group Indices.md`.
pub(crate) fn create_bind_groups(
    gpu: &GpuDevice,
    label: Option<&str>,
    layouts: &[Option<wgpu::BindGroupLayout>],
    resources: &[(BindingLocation, BoundResource)],
) -> Result<Vec<(u32, wgpu::BindGroup)>> {
    if let Some((location, _)) = resources
        .iter()
        .find(|(location, _)| !matches!(layouts.get(location.group_index as usize), Some(Some(_))))
    {
        return Err(internal_error!(
            "a resource is bound at group {}, binding {}, but the pipeline has no layout there",
            location.group_index,
            location.binding_index
        ));
    }
    gpu.catch_errors("create a bind group", || {
        layouts
            .iter()
            .enumerate()
            .filter_map(|(group_index, layout)| Some((group_index as u32, layout.as_ref()?)))
            .map(|(group_index, layout)| {
                let entries: Vec<wgpu::BindGroupEntry> = resources
                    .iter()
                    .filter(|(location, _)| location.group_index == group_index)
                    .map(|(location, resource)| wgpu::BindGroupEntry {
                        binding: location.binding_index,
                        resource: match resource {
                            BoundResource::UniformBuffer(buffer) => buffer.as_entire_binding(),
                            BoundResource::StorageBuffer(buffer) => {
                                wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: &buffer.buffer,
                                    offset: 0,
                                    size: wgpu::BufferSize::new(buffer.size_in_bytes),
                                })
                            }
                            BoundResource::Texture { view, .. } => {
                                wgpu::BindingResource::TextureView(view)
                            }
                            BoundResource::Sampler(sampler) => {
                                wgpu::BindingResource::Sampler(sampler)
                            }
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
