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
#[derive(Debug, Clone, Hash, InputPins)]
pub struct Binding {
    pub location: BindingLocation,
    #[input_pins]
    pub resource: BindingResource,
}

#[derive(Debug, Clone, Hash, InputPins)]
pub enum BindingResource {
    UniformBuffer(InputPin<DtyUniformBuffer>),
    Texture(InputPin<DtyAnyImage>),
    DepthTexture(InputPin<DtyDepthImage>),
    Sampler(InputPin<DtySampler>),
    /// `format` is the one the shader declares: an image of another format
    /// is bound through a converted copy.
    StorageTexture {
        image: InputPin<DtyAnyImage>,
        format: wgpu::TextureFormat,
        access: BindingAccess,
    },
    /// A column, bound as an array of `element`, the encoding and format the
    /// shader declares: a buffer in another one is bound converted
    /// (`BufferData::to_gpu_buffer`). Never
    /// `Write(Overwrite)`: WGSL has no write-only storage buffer.
    StorageBuffer {
        buffer: InputPin<DtyAnyBuffer>,
        element: Stored,
        access: BindingAccess,
        /// Where the count of a written buffer's elements is: a `Count`
        /// binding of the same pass, which makes the written buffer's length
        /// that count, its capacity the buffer's - a count the shader appends
        /// through, or one it reads, when it writes as many elements as that
        /// count says. `None` keeps the buffer's length.
        counted_by: Option<BindingLocation>,
        /// Whether the shader reads its `arrayLength`, which an empty buffer
        /// gets wrong (`BoundResource::storage_buffer`).
        length_read: bool,
    },
    /// A count, bound as a `u32` (`var<storage, read> count: u32`), or
    /// written as an atomic a shader appends through
    /// (`var<storage, read_write> count: atomic<u32>`), its next version an
    /// output of the pass, counted on the GPU.
    Count {
        count: InputPin<DtyCount>,
        access: BindingAccess,
        /// For a written count, a storage buffer binding of the same pass,
        /// read or written, whose capacity bounds it: a count the shader
        /// writes counting no buffer, at most as many as that buffer holds.
        /// `None` bounds it by the buffers it counts alone.
        bounded_by: Option<BindingLocation>,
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

impl Binding {
    pub fn access(&self) -> BindingAccess {
        match &self.resource {
            BindingResource::UniformBuffer(_)
            | BindingResource::Texture(_)
            | BindingResource::DepthTexture(_)
            | BindingResource::Sampler(_) => BindingAccess::Read,
            BindingResource::StorageTexture { access, .. }
            | BindingResource::StorageBuffer { access, .. }
            | BindingResource::Count { access, .. } => *access,
        }
    }

    /// What a pass reading or writing it is doing, which a warning or an
    /// error says.
    pub(crate) fn binding_doing(&self) -> String {
        let resource = match &self.resource {
            BindingResource::UniformBuffer(_) => "uniform buffer",
            BindingResource::Texture(_) | BindingResource::DepthTexture(_) => "texture",
            BindingResource::Sampler(_) => "sampler",
            BindingResource::StorageTexture { .. } => "storage texture",
            BindingResource::StorageBuffer { .. } => "storage buffer",
            BindingResource::Count { .. } => "count",
        };
        let verb = match self.access() {
            BindingAccess::Read => "binding",
            BindingAccess::Write(_) => "writing",
        };
        format!(
            "{verb} the {resource} at group {}, binding {}",
            self.location.group_index, self.location.binding_index
        )
    }

    /// A binding the shader only reads, held as its pooled allocation: a bind
    /// group, like a view, does not keep an allocation out of reuse, so the
    /// pass holds it until it has recorded its commands.
    pub(crate) fn resolve_read(&self, ctx: &mut GpuContext) -> Result<BoundResource> {
        Ok(match &self.resource {
            BindingResource::UniformBuffer(pin) => {
                BoundResource::UniformBuffer(ctx.resolve(pin)?.buffer)
            }
            BindingResource::Texture(pin) => BoundResource::sampled(ctx.resolve_image(pin)?),
            // Identical to `Texture` on purpose: the split exists for
            // graph-build validation, not for execution.
            BindingResource::DepthTexture(pin) => BoundResource::sampled(ctx.resolve_image(pin)?),
            BindingResource::Sampler(pin) => BoundResource::Sampler(ctx.resolve(pin)?),
            BindingResource::StorageTexture {
                image,
                format,
                access: BindingAccess::Read,
            } => {
                let image = ctx.resolve(image)?;
                let required = TextureRequirement {
                    usage: wgpu::TextureUsages::STORAGE_BINDING,
                    format: *format,
                };
                warn_if_narrowing(ctx, &image, *format, || self.binding_doing())?;
                BoundResource::storage(image.bindable_texture(required, &mut ctx.frame_context())?)
            }
            BindingResource::StorageBuffer {
                buffer,
                element,
                access: BindingAccess::Read,
                length_read,
                ..
            } => BoundResource::storage_buffer(
                &ctx.resolve(buffer)?,
                *element,
                *length_read,
                &mut ctx.frame_context(),
            )
            .with_context(|| self.binding_doing())?,
            BindingResource::Count {
                count,
                access: BindingAccess::Read,
                ..
            } => {
                let count = ctx.resolve(count)?;
                let buffer = count.to_gpu_buffer(&mut ctx.frame_context())?;
                BoundResource::StorageBuffer {
                    buffer,
                    size_in_bytes: size_of::<u32>() as u64,
                    misread_length: false,
                }
            }
            BindingResource::StorageTexture {
                access: BindingAccess::Write(_),
                ..
            }
            | BindingResource::StorageBuffer {
                access: BindingAccess::Write(_),
                ..
            }
            | BindingResource::Count {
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
    /// Bound as its `size_in_bytes`, not the whole pooled buffer, so
    /// `arrayLength` counts its elements.
    StorageBuffer {
        buffer: PooledBuffer,
        size_in_bytes: u64,
        /// Whether the shader reads an `arrayLength` this binding gets
        /// wrong: an empty buffer's, bound over the room for one element. A
        /// pass running nothing never reads it, and builds no bind group; one
        /// that runs is refused when it builds them (`create_bind_groups`).
        misread_length: bool,
    },
    Texture {
        /// Never read, only held: the view does not keep it out of reuse.
        _texture: PooledTexture,
        view: wgpu::TextureView,
    },
    Sampler(wgpu::Sampler),
}

impl BoundResource {
    /// `buffer` bound as an array of `element`, over its elements. WGSL has no
    /// empty array, so an empty buffer is bound over the room for one
    /// (`ELEMENT_ROOM_IN_BYTES`), which a shader indexing it by a count of 0
    /// never reads, but whose `arrayLength` is 1: its `misread_length` when
    /// the shader reads it (`length_read`).
    pub(crate) fn storage_buffer(
        buffer: &BufferData,
        element: Stored,
        length_read: bool,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Self> {
        let (bound, size_in_bytes) = buffer.to_gpu_buffer(element, ctx)?;
        if size_in_bytes > 0 {
            return Ok(BoundResource::StorageBuffer {
                buffer: bound,
                size_in_bytes,
                misread_length: false,
            });
        }
        let size_in_bytes = buffer_element_size_in_bytes(&element)?;
        if bound.size() < size_in_bytes {
            return Err(internal_error!(
                "an empty buffer of {element:?} has no room for an element to be bound over"
            ));
        }
        Ok(BoundResource::StorageBuffer {
            buffer: bound,
            size_in_bytes,
            misread_length: length_read,
        })
    }

    /// Through a view of its whole mip chain.
    pub(crate) fn sampled(texture: PooledTexture) -> Self {
        let view = texture.whole_view().clone();
        BoundResource::Texture {
            _texture: texture,
            view,
        }
    }

    /// Through a view of mip 0: a storage binding addresses a single level.
    pub(crate) fn storage(texture: PooledTexture) -> Self {
        let view = texture.base_level_view().clone();
        BoundResource::Texture {
            _texture: texture,
            view,
        }
    }
}

/// `image` made writable for a pass writing it as `usage` in `format`
/// (`ImageData::into_writable`), and its texture: the pass's output at
/// `output_index`. An update narrowing the image's format warns, saying what
/// the pass was `doing`.
pub(crate) fn writable_texture(
    image: ImageData,
    mode: WriteMode,
    usage: wgpu::TextureUsages,
    format: wgpu::TextureFormat,
    output_index: usize,
    doing: impl FnOnce() -> String,
    ctx: &mut GpuContext,
) -> Result<(ImageData, PooledTexture)> {
    if mode == WriteMode::Update {
        warn_if_narrowing(ctx, &image, format, doing)?;
    }
    let image = image.into_writable(
        ctx.output_key(output_index),
        mode,
        TextureRequirement { usage, format },
        &mut ctx.frame_context(),
    )?;
    let texture = image.to_gpu_texture(&mut ctx.frame_context())?;
    Ok((image, texture))
}

/// A pipeline's bind group layouts, resolved from their pins (position =
/// group index; a `None` is an empty `@group(N)`). More groups than the GPU
/// supports is a user error.
pub(crate) fn resolve_bind_group_layouts(
    pins: &[Option<InputPin<DtyBindGroupLayout>>],
    ctx: &GpuContext,
) -> Result<Vec<Option<wgpu::BindGroupLayout>>> {
    let bind_group_count = pins.len() as u32;
    let max_bind_groups = ctx.shared.gpu.device.limits().max_bind_groups;
    if bind_group_count > max_bind_groups {
        return Err(user_error!(
            "the shader needs {bind_group_count} bind groups, but this GPU only supports {max_bind_groups}"
        )
        .fix("use fewer textures and uniforms in the shader"));
    }
    pins.iter()
        .map(|pin| {
            pin.as_ref()
                .map(|pin| Ok(ctx.resolve(pin)?.layout))
                .transpose()
        })
        .collect()
}

/// The layout of a pipeline binding `bind_group_layouts`, to be created
/// inside the pipeline's `catch_errors`.
pub(crate) fn create_pipeline_layout(
    gpu: &GpuDevice,
    label: Option<&str>,
    bind_group_layouts: &[Option<wgpu::BindGroupLayout>],
) -> wgpu::PipelineLayout {
    let bind_group_layouts: Vec<Option<&wgpu::BindGroupLayout>> =
        bind_group_layouts.iter().map(Option::as_ref).collect();
    gpu.device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &bind_group_layouts,
            immediate_size: 0,
        })
}

/// One bind group per layout the pipeline was created with, each built over
/// the resources bound at its group index. An empty group is a `None` layout
/// and gets no bind group. Errs on a resource at a group with no layout, and
/// on a buffer whose length the shader would read wrong: a pass builds them
/// only when it runs. See `121-Render Pass Bind Group Indices.md`.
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
    verify_no_misread_length(resources)?;
    verify_storage_buffers_fit(gpu, resources)?;
    let _scope = tracing::info_span!("create bind groups").entered();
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
                            BoundResource::StorageBuffer {
                                buffer,
                                size_in_bytes,
                                misread_length: _,
                            } => wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer,
                                offset: 0,
                                size: wgpu::BufferSize::new(*size_in_bytes),
                            }),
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

/// Errs when a pass binds a buffer whose `arrayLength` its shader reads wrong
/// (`BoundResource::storage_buffer`).
fn verify_no_misread_length(resources: &[(BindingLocation, BoundResource)]) -> Result<()> {
    let misread = resources.iter().find(|(_, resource)| {
        matches!(
            resource,
            BoundResource::StorageBuffer {
                misread_length: true,
                ..
            }
        )
    });
    let Some((location, _)) = misread else {
        return Ok(());
    };
    // TODO(Slots) the length of an empty buffer for a shader reading it:
    // given apart (a count binding), since `arrayLength` is never 0.
    Err(
        unsupported_error!("binding an empty buffer to a shader reading its length")
            .fix("give the Table at least one row")
            .context(format!(
                "binding the storage buffer at group {}, binding {}",
                location.group_index, location.binding_index
            )),
    )
}

/// Errs when a pass binds a storage buffer larger than the GPU binds at once
/// (`max_storage_buffer_binding_size`, 128 MiB on some): the user's to shrink,
/// where wgpu's validation would call it a bug.
fn verify_storage_buffers_fit(
    gpu: &GpuDevice,
    resources: &[(BindingLocation, BoundResource)],
) -> Result<()> {
    let limit_in_bytes = gpu.device.limits().max_storage_buffer_binding_size;
    let too_large = resources
        .iter()
        .find_map(|(location, resource)| match resource {
            BoundResource::StorageBuffer { size_in_bytes, .. }
                if *size_in_bytes > limit_in_bytes =>
            {
                Some((location, *size_in_bytes))
            }
            _ => None,
        });
    let Some((location, size_in_bytes)) = too_large else {
        return Ok(());
    };
    Err(user_error!(
        "a buffer of {size_in_bytes} bytes is larger than this GPU binds at once ({limit_in_bytes} bytes)"
    )
    .fix("use fewer particles or rows, or a smaller image")
    .context(format!(
        "binding the storage buffer at group {}, binding {}",
        location.group_index, location.binding_index
    )))
}
