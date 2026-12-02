use crate::buffer_data::BufferData;
use crate::count_data::CountData;
use crate::gpu::cache_store::PooledBuffer;
use crate::graph::Key;
use crate::image_data::ImageData;
use crate::index_buffer_data::IndexBufferData;
use crate::prelude::{OpIndex, Plumbing};
use crate::text_data::{GlyphInfoMap, TextLayoutData};
use crate::vertex_buffer_data::VertexBufferData;
use slots::prelude::Value;
use std::sync::{Arc, Mutex};
use utils::{Error, OptionExt, Result};

/// The universal data type that flows between operations.
/// Most variants are cheap to clone (images and buffers are
/// `Arc`-backed); the exception is `Value::Text` / `Value::Path`, whose clone
/// heap-allocates - acceptable in practice since these are typically small (might need to optimize later if it's a problem).
/// See `85-IrGraph and OpList.md`.
#[derive(Clone, Debug, strum::IntoStaticStr)]
pub enum Data {
    Value(Value),
    Bytes(BytesData),
    Image(ImageData),
    UniformBuffer(UniformBufferData),
    /// A `Buffer<T>` of any ValueType: a Table's column, an FFT's bins, what a
    /// compute shader binds as `var<storage>`.
    Buffer(BufferData),
    Shader(Arc<CompiledShader>),
    RenderPipeline(Arc<RenderPipelineData>),
    ComputePipeline(Arc<ComputePipelineData>),
    BindGroupLayout(BindGroupLayoutData),
    Sampler(wgpu::Sampler),
    VertexBuffer(VertexBufferData),
    IndexBuffer(IndexBufferData),
    ColorAttachment(ColorAttachmentData),
    DepthStencilAttachment(DepthStencilAttachmentData),
    /// The `Mutex` is needed because shaping and rasterizing both take
    /// `&mut FontSystem` (cosmic-text's internal caches), even though nothing
    /// mutates the font data itself.
    FontSystem(Arc<Mutex<cosmic_text::FontSystem>>),
    TextLayout(Arc<TextLayoutData>),
    GlyphInfoMap(Arc<GlyphInfoMap>),
    /// What may be missing: a file not picked yet. An `OpMatchOption`
    /// decides what each case does.
    Option(Option<Box<Data>>),
    /// How many of something there are: a Table's rows, a pass's
    /// invocations, a draw's instances.
    Count(CountData),
}

impl Data {
    /// What it holds in RAM, as far as it can be counted: a parsed font's
    /// database is not.
    pub(crate) fn cpu_bytes(&self) -> u64 {
        let bytes = match self {
            Data::Image(image) => return image.cpu_bytes(),
            Data::Bytes(bytes) => bytes.0.len(),
            Data::Buffer(buffer) => return buffer.cpu_bytes(),
            Data::Option(data) => return data.as_ref().map_or(0, |data| data.cpu_bytes()),
            Data::Value(_)
            | Data::Count(_)
            | Data::FontSystem(_)
            | Data::TextLayout(_)
            | Data::GlyphInfoMap(_)
            | Data::UniformBuffer(_)
            | Data::Shader(_)
            | Data::RenderPipeline(_)
            | Data::ComputePipeline(_)
            | Data::BindGroupLayout(_)
            | Data::Sampler(_)
            | Data::VertexBuffer(_)
            | Data::IndexBuffer(_)
            | Data::ColorAttachment(_)
            | Data::DepthStencilAttachment(_) => 0,
        };
        bytes as u64
    }

    /// What dropping it returns to the cache store's free lists: the bytes
    /// of the pooled textures and buffers it alone holds. A shader, a
    /// pipeline or a sampler is no pooled allocation.
    pub(crate) fn pooled_bytes_held_alone(&self) -> u64 {
        match self {
            Data::Image(image)
            | Data::ColorAttachment(ColorAttachmentData { image, .. })
            | Data::DepthStencilAttachment(DepthStencilAttachmentData { image, .. }) => {
                image.pooled_bytes_held_alone()
            }
            Data::Buffer(buffer) => buffer.pooled_bytes_held_alone(),
            Data::Count(CountData::OnGpu(count)) => count.bytes_held_alone(),
            Data::Count(CountData::Known(_)) => 0,
            Data::UniformBuffer(UniformBufferData { buffer })
            | Data::VertexBuffer(VertexBufferData { buffer, .. })
            | Data::IndexBuffer(IndexBufferData { buffer, .. }) => buffer.bytes_held_alone(),
            Data::Option(data) => data
                .as_ref()
                .map_or(0, |data| data.pooled_bytes_held_alone()),
            Data::Value(_)
            | Data::Bytes(_)
            | Data::FontSystem(_)
            | Data::TextLayout(_)
            | Data::GlyphInfoMap(_)
            | Data::Shader(_)
            | Data::RenderPipeline(_)
            | Data::ComputePipeline(_)
            | Data::BindGroupLayout(_)
            | Data::Sampler(_) => 0,
        }
    }

    /// What the device made from code once - a shader, a pipeline, a layout,
    /// a sampler - which a frame never makes again (`DataType::is_device_object`).
    pub(crate) fn is_device_object(&self) -> bool {
        match self {
            Data::Option(data) => data.as_ref().is_some_and(|data| data.is_device_object()),
            data => data.plumbing().is_some_and(Plumbing::is_device_object),
        }
    }

    /// The kind of plumbing it is, `None` for a slot's data (a value, an
    /// image, a buffer) and for what may be missing.
    fn plumbing(&self) -> Option<Plumbing> {
        Some(match self {
            Data::Bytes(_) => Plumbing::Bytes,
            Data::UniformBuffer(_) => Plumbing::UniformBuffer,
            Data::Shader(_) => Plumbing::Shader,
            Data::RenderPipeline(_) => Plumbing::RenderPipeline,
            Data::ComputePipeline(_) => Plumbing::ComputePipeline,
            Data::BindGroupLayout(_) => Plumbing::BindGroupLayout,
            Data::Sampler(_) => Plumbing::Sampler,
            Data::VertexBuffer(_) => Plumbing::VertexBuffer,
            Data::IndexBuffer(_) => Plumbing::IndexBuffer,
            Data::ColorAttachment(_) => Plumbing::ColorAttachment,
            Data::DepthStencilAttachment(_) => Plumbing::DepthStencilAttachment,
            Data::FontSystem(_) => Plumbing::FontSystem,
            Data::TextLayout(_) => Plumbing::TextLayout,
            Data::GlyphInfoMap(_) => Plumbing::GlyphInfoMap,
            Data::Count(_) => Plumbing::Count,
            Data::Value(_) | Data::Image(_) | Data::Buffer(_) | Data::Option(_) => return None,
        })
    }

    /// Whether it holds an object of the GPU device, which a device loss
    /// takes with it.
    pub(crate) fn holds_gpu_objects(&self) -> bool {
        match self {
            Data::Image(image) => image.is_made_on_gpu(),
            Data::Buffer(buffer) => buffer.is_made_on_gpu(),
            Data::Count(count) => count.known().is_none(),
            Data::Option(data) => data.as_ref().is_some_and(|data| data.holds_gpu_objects()),
            Data::Value(_)
            | Data::Bytes(_)
            | Data::FontSystem(_)
            | Data::TextLayout(_)
            | Data::GlyphInfoMap(_) => false,
            Data::UniformBuffer(_)
            | Data::Shader(_)
            | Data::RenderPipeline(_)
            | Data::ComputePipeline(_)
            | Data::BindGroupLayout(_)
            | Data::Sampler(_)
            | Data::VertexBuffer(_)
            | Data::IndexBuffer(_)
            | Data::ColorAttachment(_)
            | Data::DepthStencilAttachment(_) => true,
        }
    }
}

/// The raw contents of a file, before anything has interpreted them. Not a
/// ValueType, so it never reaches a project file or the value store; see
/// `148-Load Image Split.md`.
#[derive(Clone)]
pub struct BytesData(pub Arc<Vec<u8>>);

/// Prints the length rather than the contents: these blobs reach `{:?}` through
/// pin-mismatch error messages, and a whole PNG in one helps nobody.
impl std::fmt::Debug for BytesData {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "BytesData({} bytes)", self.0.len())
    }
}

#[derive(Clone, Debug)]
pub struct BindGroupLayoutData {
    pub layout: wgpu::BindGroupLayout,
}

/// A `wgpu::Buffer` produced by `OpUniformBuffer`. The buffer handle is
/// cheap to clone (Arc internally) so downstream render-pass ops can bind
/// it without copying.
#[derive(Clone, Debug)]
pub struct UniformBufferData {
    pub buffer: PooledBuffer,
}

/// One compiled shader stage produced by `OpShaderModule`. `entry_point` is the
/// name the pipeline links against.
#[derive(Clone, Debug)]
pub struct CompiledShader {
    pub module: wgpu::ShaderModule,
    pub entry_point: String,
}

/// A linked render pipeline produced by `OpRenderPipeline`.
#[derive(Clone, Debug)]
pub struct RenderPipelineData {
    pub pipeline: wgpu::RenderPipeline,
    /// Slot N's step mode, from the pipeline's own vertex buffer layouts. The
    /// render pass needs it to tell a per-vertex buffer from a per-instance one
    /// when it resolves an absent `vertex_end` / `instance_end`, and the
    /// pipeline is where that fact already lives - deliberately *only* the step
    /// modes, not the strides, so the pass still cannot derive a count from a
    /// buffer's byte size (see `141-Geometry Pass Node.md`).
    pub vertex_step_modes: Vec<wgpu::VertexStepMode>,
    /// One per color target: the pass renders its Nth attachment in the Nth
    /// format, through a converted copy when the image's format differs.
    pub color_formats: Vec<wgpu::TextureFormat>,
    /// The depth attachment's format, when the pipeline has a depth state.
    pub depth_format: Option<wgpu::TextureFormat>,
    /// The layouts it was created with, one per `@group(N)` (`None` for an
    /// empty group): a pass builds its bind groups on them, so a group and
    /// the pipeline can never disagree on a layout.
    pub bind_group_layouts: Vec<Option<wgpu::BindGroupLayout>>,
}

/// A linked compute pipeline produced by `OpComputePipeline`.
#[derive(Clone, Debug)]
pub struct ComputePipelineData {
    pub pipeline: wgpu::ComputePipeline,
    /// The layouts it was created with, as `RenderPipelineData::bind_group_layouts`.
    pub bind_group_layouts: Vec<Option<wgpu::BindGroupLayout>>,
}

#[derive(Clone, Debug)]
pub struct ColorAttachmentData {
    pub image: ImageData,
    pub ops: wgpu::Operations<wgpu::Color>,
}

#[derive(Clone, Debug)]
pub struct DepthStencilAttachmentData {
    pub image: ImageData,
    pub depth_ops: wgpu::Operations<f32>,
}

/// A value with its key: what a function is called with, read by its
/// parameters.
#[derive(Clone, Debug)]
pub struct KeyedData {
    pub key: Key,
    pub data: Data,
}

impl KeyedData {
    /// A value, keyed by itself.
    pub fn of_value(value: Value) -> Self {
        Self {
            key: Key::of(&value),
            data: Data::Value(value),
        }
    }
}

/// An operation's cached outputs (one per output pin, in `output_pin_specs()`
/// order) plus the key they were produced under. All outputs of an op are
/// produced together and cached under the one key.
#[derive(Clone, Debug)]
pub struct KeyedOutputs {
    pub key: Key,
    /// `None` for one its op did not compute, read by nothing under this key:
    /// a call's output its caller does not read (`ExecuteOutcome::ReadyExceptUnread`).
    pub outputs: Vec<Option<Data>>,
    /// What degrades the outputs without failing them, read by whoever
    /// shows them: it goes away with its cause, since an output computed
    /// without the cause carries none.
    pub warnings: Vec<Error>,
}

impl KeyedOutputs {
    /// `data` alone under `key`, degraded by nothing.
    pub fn single(key: Key, data: Data) -> Self {
        Self {
            key,
            outputs: vec![Some(data)],
            warnings: Vec::new(),
        }
    }

    /// Output `index` of `op`, which these are.
    pub fn output(&self, op: OpIndex, index: usize) -> Result<&Data> {
        self.outputs
            .get(index)
            .with_internal_context(|| no_such_output(op, index))?
            .as_ref()
            .with_internal_context(|| {
                format!("output {index} of operation {op:?} was not computed (pull bug)")
            })
    }

    /// The outputs it holds, those not computed left out.
    pub(crate) fn computed(&self) -> impl Iterator<Item = &Data> {
        self.outputs.iter().flatten()
    }
}

/// An op's outputs a pull holds until their last reader ran.
pub(crate) enum TransientOutputs {
    /// Published too, and so never handed over: shared with the store.
    Shared(Arc<KeyedOutputs>),
    /// Not kept past the pull.
    Owned {
        /// `None` once handed over to its last reader, or not computed.
        outputs: Vec<Option<Data>>,
        warnings: Vec<Error>,
    },
}

impl From<KeyedOutputs> for TransientOutputs {
    fn from(outputs: KeyedOutputs) -> Self {
        TransientOutputs::Owned {
            outputs: outputs.outputs,
            warnings: outputs.warnings,
        }
    }
}

impl TransientOutputs {
    /// Output `index` of `op`, which these are.
    pub(crate) fn output(&self, op: OpIndex, index: usize) -> Result<&Data> {
        match self {
            TransientOutputs::Shared(outputs) => outputs.output(op, index),
            TransientOutputs::Owned { outputs, .. } => outputs
                .get(index)
                .with_internal_context(|| no_such_output(op, index))?
                .as_ref()
                .with_internal_context(|| {
                    format!(
                        "output {index} of operation {op:?} was handed over to another reader, or not computed (pull bug)"
                    )
                }),
        }
    }

    pub(crate) fn warnings(&self) -> &[Error] {
        match self {
            TransientOutputs::Shared(outputs) => &outputs.warnings,
            TransientOutputs::Owned { warnings, .. } => warnings,
        }
    }

    /// Output `index`, handed over to its last reader: `None` when there is
    /// no such output to hand over, `Some(None)` once it was.
    pub(crate) fn hand_over(&mut self, index: usize) -> Option<Option<Data>> {
        match self {
            TransientOutputs::Shared(_) => None,
            TransientOutputs::Owned { outputs, .. } => outputs.get_mut(index).map(Option::take),
        }
    }
}

fn no_such_output(op: OpIndex, index: usize) -> String {
    format!("operation {op:?} has no output {index} (compiler bug)")
}
