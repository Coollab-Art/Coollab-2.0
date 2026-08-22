use crate::audio::AudioCapture;
use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::{PooledTexture, TexturePool};
use crate::prelude::*;
use std::collections::HashMap;
use values::prelude::{EnumValueBridge, ImageSizeValue, Value};
use variables::prelude::VariableStore;

/// GPU resources for texture-oriented `ImageData` operations (upload, resize, readback).
/// Construct via `Runtime::texture_context` or `GpuContext::texture_context`.
pub struct TextureContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub texture_pool: &'a mut TexturePool,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub blitter_cache: &'a mut BlitterCache,
}

/// Shared resources that don't belong to any specific graph.
pub struct SharedContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub variables: &'a dyn VariableStore,
    /// `None` for a graph whose output is a CPU value - see `ResolveContext`.
    pub render_size: Option<ImageSize>,
    pub encoder: &'a mut Option<wgpu::CommandEncoder>,
    pub texture_pool: &'a mut TexturePool,
    pub flat_colors: &'a mut FlatColorLibrary,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub blitter_cache: &'a mut BlitterCache,
    pub audio_capture: Option<&'a AudioCapture>,
}

impl<'a> SharedContext<'a> {
    /// Reborrow all fields with a shorter lifetime.
    pub fn reborrow(&mut self) -> SharedContext<'_> {
        SharedContext {
            wgpu: self.wgpu,
            variables: self.variables,
            render_size: self.render_size,
            encoder: self.encoder,
            texture_pool: self.texture_pool,
            flat_colors: self.flat_colors,
            mipmap_generator: self.mipmap_generator,
            blitter_cache: self.blitter_cache,
            audio_capture: self.audio_capture,
        }
    }
}

/// This operation's gathered inputs: the cached outputs of each producing
/// operation it depends on, keyed by `OpIndex`, plus the enclosing sequence's
/// source pool and external (`GraphInput`) inputs. An operation resolves its own
/// typed pins against this via `GpuContext::resolve_*`.
#[derive(Clone, Copy)]
pub struct OpInputs<'a> {
    pub operation_outputs: &'a HashMap<OpIndex, Arc<VersionedOutputs>>,
    pub sources: &'a [Source],
    pub graph_inputs: &'a [&'a VersionedData],
}

impl<'a> OpInputs<'a> {
    fn operation_outputs(&self, op: OpIndex) -> Result<&VersionedOutputs> {
        self.operation_outputs
            .get(&op)
            .map(Arc::as_ref)
            .ok_or_else(|| format!("operation outputs {op:?} were not gathered").into())
    }

    /// One specific output of a producing operation.
    pub fn operation_output(&self, op: OpIndex, output: usize) -> Result<&Data> {
        let outputs = self.operation_outputs(op)?;
        outputs.outputs.get(output).ok_or_else(|| {
            format!(
                "operation {op:?} has {} outputs but output {output} was requested (compiler bug)",
                outputs.outputs.len()
            )
            .into()
        })
    }

    /// The version a producing operation's outputs were produced at (one version
    /// per op - all its outputs are produced together).
    pub fn operation_version(&self, op: OpIndex) -> Result<u64> {
        Ok(self.operation_outputs(op)?.version)
    }

    pub fn source(&self, index: SourceIndex) -> Result<Source> {
        self.sources
            .get(index.0)
            .cloned()
            .ok_or_else(|| format!("source {index:?} out of range").into())
    }

    pub fn graph_input(&self, slot: usize) -> Result<&VersionedData> {
        self.graph_inputs
            .get(slot)
            .copied()
            .ok_or_else(|| format!("graph input slot {slot} not supplied").into())
    }

    /// Resolve a value pin to its current `Value` (a producing op's output, a
    /// constant, or a variable's current value). Needs only `variables`, no GPU
    /// state.
    pub fn resolve_value(
        &self,
        from: OutputPinRef,
        variables: &dyn VariableStore,
    ) -> Result<Value> {
        match from {
            OutputPinRef::Operation { op, output } => match self.operation_output(op, output)? {
                Data::Value(value) => Ok(value.clone()),
                other => Err(format!("value pin fed by non-value data {other:?}").into()),
            },
            OutputPinRef::Source(index) => match self.source(index)? {
                Source::Constant(value) => Ok(value),
                Source::Variable(id) => variables
                    .get(&id)
                    .map(|named| named.value.to_value())
                    .ok_or_else(|| format!("value pin's variable '{id}' not found").into()),
                source @ (Source::RenderSize | Source::Date | Source::GraphInput { .. }) => {
                    Err(format!("value pin fed by source {source:?} (compiler bug)").into())
                }
            },
        }
    }
}

/// Context passed to each operation's `execute`. Carries this operation's
/// resolved inputs (`OpInputs`) plus ambient GPU/resource state. The operation
/// resolves its own typed pins via the `resolve_*` methods. See
/// `85-IrGraph and OpList.md`.
pub struct GpuContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub variables: &'a dyn VariableStore,
    /// `None` for a graph whose output is a CPU value - see `ResolveContext`.
    pub render_size: Option<ImageSize>,
    /// Shared command encoder for GPU ops, created lazily and flushed when a CPU
    /// op needs GPU results or at end of frame.
    pub encoder: &'a mut Option<wgpu::CommandEncoder>,
    /// Ops must acquire textures from here, never `device.create_texture()`.
    pub texture_pool: &'a mut TexturePool,
    pub flat_colors: &'a mut FlatColorLibrary,
    pub frame_histories: &'a mut FrameHistoryStore,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub blitter_cache: &'a mut BlitterCache,
    pub audio_capture: Option<&'a AudioCapture>,
    pub inputs: OpInputs<'a>,
}

impl<'a> GpuContext<'a> {
    pub fn new(
        shared: SharedContext<'a>,
        frame_histories: &'a mut FrameHistoryStore,
        inputs: OpInputs<'a>,
    ) -> Self {
        Self {
            wgpu: shared.wgpu,
            variables: shared.variables,
            render_size: shared.render_size,
            encoder: shared.encoder,
            texture_pool: shared.texture_pool,
            flat_colors: shared.flat_colors,
            mipmap_generator: shared.mipmap_generator,
            blitter_cache: shared.blitter_cache,
            frame_histories,
            audio_capture: shared.audio_capture,
            inputs,
        }
    }

    pub fn texture_context(&mut self) -> TextureContext<'_> {
        TextureContext {
            wgpu: self.wgpu,
            texture_pool: self.texture_pool,
            mipmap_generator: self.mipmap_generator,
            blitter_cache: self.blitter_cache,
        }
    }

    /// `texture_context` plus the frame encoder, for texture work that also
    /// records GPU commands. Errors when no encoder is active (only GPU ops get one).
    pub fn texture_context_and_encoder(
        &mut self,
    ) -> Result<(TextureContext<'_>, &mut wgpu::CommandEncoder)> {
        let encoder = self
            .encoder
            .as_mut()
            .ok_or("texture_context_and_encoder called without an encoder")?;
        Ok((
            TextureContext {
                wgpu: self.wgpu,
                texture_pool: self.texture_pool,
                mipmap_generator: self.mipmap_generator,
                blitter_cache: self.blitter_cache,
            },
            encoder,
        ))
    }

    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) -> Result<()> {
        let device = &self.wgpu.device;
        let encoder = self
            .encoder
            .as_mut()
            .ok_or("generate_mipmaps called without an encoder")?;
        self.mipmap_generator.generate(device, encoder, texture);
        Ok(())
    }

    pub fn shared_context(&mut self) -> SharedContext<'_> {
        SharedContext {
            wgpu: self.wgpu,
            variables: self.variables,
            render_size: self.render_size,
            encoder: self.encoder,
            texture_pool: self.texture_pool,
            flat_colors: self.flat_colors,
            mipmap_generator: self.mipmap_generator,
            blitter_cache: self.blitter_cache,
            audio_capture: self.audio_capture,
        }
    }

    // --- Typed pin resolution -------------------------------------------------

    /// Resolve an image-category pin to a GPU texture.
    pub fn resolve_image(&mut self, from: OutputPinRef) -> Result<PooledTexture> {
        let data = match from {
            OutputPinRef::Operation { op, output } => {
                self.inputs.operation_output(op, output)?.clone()
            }
            OutputPinRef::Source(index) => match self.inputs.source(index)? {
                Source::GraphInput { slot } => self.inputs.graph_input(slot)?.data.clone(),
                source @ (Source::Constant(_)
                | Source::Variable(_)
                | Source::RenderSize
                | Source::Date) => {
                    return Err(format!(
                        "image pin fed by non-image source {source:?} (compiler bug)"
                    )
                    .into());
                }
            },
        };
        match data {
            Data::Image(image) => image.as_gpu_texture(&mut self.texture_context()),
            other => Err(format!("image pin fed by non-image data {other:?}").into()),
        }
    }

    /// The producer's `ImageData` plus that producer op's output version - what
    /// `OpFrameHistoryWrite` needs to capture a frame, and why it can't use
    /// `resolve_image`:
    /// - It needs the `ImageData`, not the `PooledTexture` `resolve_image` yields
    ///   (that's for binding). The ring stores the `ImageData` and hands it back as
    ///   `Data::Image`, and retaining it is what keeps the pooled texture alive
    ///   across frames (Arc-backed, no blit).
    /// - It needs the producer's output version to tag the stored frame, so
    ///   `OpFrameHistoryRead::version()` can tell distinct frames apart. The typed
    ///   `resolve_*` helpers throw that version away; here we read it off the
    ///   gathered `VersionedOutputs` directly.
    ///
    /// Only an operation output or subgraph `GraphInput` can feed an image pin.
    pub fn resolve_image_with_version(&self, from: OutputPinRef) -> Result<(ImageData, u64)> {
        let (data, version) = match from {
            OutputPinRef::Operation { op, output } => {
                let outputs = self.inputs.operation_outputs(op)?;
                let data = outputs.outputs.get(output).ok_or_else(|| {
                    format!("operation {op:?} has no output {output} (compiler bug)")
                })?;
                (data, outputs.version)
            }
            OutputPinRef::Source(index) => match self.inputs.source(index)? {
                Source::GraphInput { slot } => {
                    let versioned = self.inputs.graph_input(slot)?;
                    (&versioned.data, versioned.version)
                }
                other => {
                    return Err(format!(
                        "frame-history image pin fed by source {other:?} (compiler bug)"
                    )
                    .into());
                }
            },
        };
        match data {
            Data::Image(image) => Ok((image.clone(), version)),
            other => Err(format!(
                "frame-history image pin fed by non-image data {other:?} (compiler bug)"
            )
            .into()),
        }
    }

    /// Resolve a uniform-buffer pin to its GPU buffer (cheap Arc clone).
    pub fn resolve_uniform_buffer(&self, from: OutputPinRef) -> Result<wgpu::Buffer> {
        self.resolve_operation_data(from, "uniform-buffer", |data| match data {
            Data::UniformBuffer(uniform_buffer) => Some(uniform_buffer.buffer.clone()),
            _ => None,
        })
    }

    /// Resolve a bytes pin to its file contents (cheap Arc clone).
    pub fn resolve_bytes(&self, from: OutputPinRef) -> Result<Arc<Vec<u8>>> {
        self.resolve_operation_data(from, "bytes", |data| match data {
            Data::Bytes(bytes) => Some(bytes.0.clone()),
            _ => None,
        })
    }

    /// Resolve a shader pin to its compiled module (cheap Arc clone).
    pub fn resolve_shader(&self, from: OutputPinRef) -> Result<std::sync::Arc<CompiledShader>> {
        self.resolve_operation_data(from, "shader", |data| match data {
            Data::Shader(shader) => Some(shader.clone()),
            _ => None,
        })
    }

    /// Resolve a render-pipeline pin to its linked pipeline (cheap Arc clone).
    pub fn resolve_render_pipeline(
        &self,
        from: OutputPinRef,
    ) -> Result<std::sync::Arc<RenderPipelineData>> {
        self.resolve_operation_data(from, "render-pipeline", |data| match data {
            Data::RenderPipeline(pipeline) => Some(pipeline.clone()),
            _ => None,
        })
    }

    /// Resolve a compute-pipeline pin to its linked pipeline (cheap Arc clone).
    pub fn resolve_compute_pipeline(
        &self,
        from: OutputPinRef,
    ) -> Result<std::sync::Arc<ComputePipelineData>> {
        self.resolve_operation_data(from, "compute-pipeline", |data| match data {
            Data::ComputePipeline(pipeline) => Some(pipeline.clone()),
            _ => None,
        })
    }

    /// Resolve a bind-group-layout pin to its layout (cheap Arc clone).
    pub fn resolve_bind_group_layout(&self, from: OutputPinRef) -> Result<wgpu::BindGroupLayout> {
        self.resolve_operation_data(from, "bind-group-layout", |data| match data {
            Data::BindGroupLayout(layout) => Some(layout.layout.clone()),
            _ => None,
        })
    }

    /// Resolve a sampler pin to its sampler (cheap Arc clone).
    pub fn resolve_sampler(&self, from: OutputPinRef) -> Result<wgpu::Sampler> {
        self.resolve_operation_data(from, "sampler", |data| match data {
            Data::Sampler(sampler) => Some(sampler.clone()),
            _ => None,
        })
    }

    /// Resolve a bind-group pin to its bind group (cheap Arc clone).
    pub fn resolve_bind_group(&self, from: OutputPinRef) -> Result<wgpu::BindGroup> {
        self.resolve_operation_data(from, "bind-group", |data| match data {
            Data::BindGroup(bind_group) => Some(bind_group.bind_group.clone()),
            _ => None,
        })
    }

    /// Resolve a font-system pin to its shared font system (cheap Arc clone).
    pub fn resolve_font_system(
        &self,
        from: OutputPinRef,
    ) -> Result<Arc<std::sync::Mutex<cosmic_text::FontSystem>>> {
        self.resolve_operation_data(from, "font-system", |data| match data {
            Data::FontSystem(font_system) => Some(font_system.clone()),
            _ => None,
        })
    }

    /// Resolve a text-layout pin to its shaped layout (cheap Arc clone).
    pub fn resolve_text_layout(&self, from: OutputPinRef) -> Result<Arc<TextLayoutData>> {
        self.resolve_operation_data(from, "text-layout", |data| match data {
            Data::TextLayout(layout) => Some(layout.clone()),
            _ => None,
        })
    }

    /// Resolve a glyph-atlas pin to its atlas (cheap Arc clone).
    pub fn resolve_glyph_info_map(&self, from: OutputPinRef) -> Result<Arc<GlyphInfoMap>> {
        self.resolve_operation_data(from, "glyph-info-map", |data| match data {
            Data::GlyphInfoMap(glyph_info) => Some(glyph_info.clone()),
            _ => None,
        })
    }

    /// The shared shape of the resolvers above: such a pin must be fed by an
    /// operation, and the gathered output must hold the right `Data` variant
    /// (`extract` returns `None` on any other). `pin_kind` names the pin in the
    /// compiler-bug errors.
    fn resolve_operation_data<T>(
        &self,
        from: OutputPinRef,
        pin_kind: &str,
        extract: impl FnOnce(&Data) -> Option<T>,
    ) -> Result<T> {
        let OutputPinRef::Operation { op, output } = from else {
            return Err(
                format!("{pin_kind} pin must be fed by an operation (compiler bug)").into(),
            );
        };
        let data = self.inputs.operation_output(op, output)?;
        extract(data).ok_or_else(|| format!("{pin_kind} pin fed by {data:?} (compiler bug)").into())
    }

    /// Resolve a value pin to its current `Value`.
    pub fn resolve_value(&self, from: OutputPinRef) -> Result<Value> {
        // `RenderSize` needs the ambient render size, which lives here and not on
        // `OpInputs`. Resolve it here.
        // See `97-ImageSize Value and Conversions.md`.
        if let OutputPinRef::Source(index) = from
            && let Source::RenderSize = self.inputs.source(index)?
        {
            let render_size = self.render_size.ok_or(
                "This graph reads the render size, but it produces a value rather than an image, so it has no render size. Output an image, or drop the render-size node.",
            )?;
            return Ok(Value::ImageSize(ImageSizeValue(render_size)));
        }
        self.inputs.resolve_value(from, self.variables)
    }

    /// Resolves a count pin (a workgroup count, a vertex index, ...) to the
    /// `u32` the GPU takes. A non-`Int` value is a compiler bug; a negative or
    /// oversized one is a user error, and both name the pin, since a count pin
    /// is otherwise indistinguishable from its siblings in the message.
    pub fn resolve_count(&self, pin: &InputPin<DtyInt>, pin_name: &str) -> Result<u32> {
        let Value::Int(value) = self.resolve_value(pin.from)? else {
            return Err(format!("{pin_name} pin fed by a non-int value (compiler bug)").into());
        };
        u32::try_from(value.0).map_err(|_| {
            format!(
                "{pin_name} is {}, but a count must be between 0 and {}",
                value.0,
                u32::MAX
            )
            .into()
        })
    }

    /// `None` for an absent pin - the caller supplies that pin's identity.
    pub fn resolve_optional_count(
        &self,
        pin: &Option<InputPin<DtyInt>>,
        pin_name: &str,
    ) -> Result<Option<u32>> {
        pin.as_ref()
            .map(|pin| self.resolve_count(pin, pin_name))
            .transpose()
    }

    pub fn resolve_image_size(
        &self,
        pin: &InputPin<DtyImageSize>,
        pin_name: &str,
    ) -> Result<ImageSize> {
        match self.resolve_value(pin.from)? {
            Value::ImageSize(size) => Ok(size.0),
            other => Err(format!("{pin_name} pin fed by {other:?} (compiler bug)").into()),
        }
    }

    /// Resolve an `Enum` value pin to its Rust enum via `EnumValueBridge`.
    pub fn resolve_enum<T: EnumValueBridge>(&self, from: OutputPinRef) -> Result<T> {
        let value = self.resolve_value(from)?;
        T::from_value(&value).map_err(|error| format!("{}: {error}", T::NAME).into())
    }

    /// Resolve a pin fed by an operation output or a `GraphInput` to its `Data`
    /// (used for audio buffers and CPU-side image access).
    pub fn resolve_data(&self, from: OutputPinRef) -> Result<Data> {
        match from {
            OutputPinRef::Operation { op, output } => {
                Ok(self.inputs.operation_output(op, output)?.clone())
            }
            OutputPinRef::Source(index) => match self.inputs.source(index)? {
                Source::GraphInput { slot } => Ok(self.inputs.graph_input(slot)?.data.clone()),
                source @ (Source::Constant(_)
                | Source::Variable(_)
                | Source::RenderSize
                | Source::Date) => {
                    Err(format!("data pin fed by source {source:?} (compiler bug)").into())
                }
            },
        }
    }
}
