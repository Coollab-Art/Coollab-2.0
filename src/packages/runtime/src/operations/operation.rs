//! The generated, executable ops. `Operation` is the closed opcode set, one
//! variant per `Op*` struct, run through `Execute`. Each variant
//! holds its inputs as typed `InputPin`s (the edge lives on the pin); `Source`s
//! and inter-operation edges are referenced via `OutputPinRef`. See
//! `85-IrGraph and OpList.md`.

use crate::graph::{Execute, GpuContext, OpOutput};
use crate::jobs::Placeholder;
use crate::operations::prelude::*;
use crate::operations::video_player_unsupported;
use utils::Result;

pub use super::audio::OpPerChannel;
pub use super::gpu::{
    OpColorAttachment, OpComputePass, OpDepthStencilAttachment, OpIndexBuffer, OpRenderPass,
    OpUninitializedDepth, OpUninitializedImage, OpVertexBuffer, OpZeroedBuffer,
};
pub use super::image::OpResizeImage;
pub use super::op_call::OpCall;
pub use super::op_switcher::{OpSwitcher, Transition};
pub use super::text::{
    OpAnimateTextFall, OpAnimateTextRotate, OpAnimateTextScale, OpFloatToText,
    OpGenerateGlyphAtlas, OpMarkdownToRichText, OpParseFont, OpParseString, OpPlainTextToRichText,
    OpShapeText, OpTextMesher, OpTextTemplate,
};
pub use super::value::OpMathExpression;

/// The closed opcode set. `GraphInput` and the value sources are `Source`s (not
/// here); subgraphs are inlined away by `codegen` (no variant), and a gated
/// body is a function an op calls. Each variant holds one `Op*` struct, run
/// through `Execute`.
#[derive(Debug, Clone, Hash)]
pub enum Operation {
    // Boxed because OpRenderPass is much larger than the other variants.
    RenderPass(Box<OpRenderPass>),
    ComputePass(Box<OpComputePass>),
    StateRead(OpStateRead),
    StateWrite(OpStateWrite),
    ShaderModule(OpShaderModule),
    BindGroupLayout(OpBindGroupLayout),
    Sampler(OpSampler),
    RenderPipeline(OpRenderPipeline),
    ComputePipeline(OpComputePipeline),
    FlatColorImage(OpFlatColorImage),
    UninitializedDepth(OpUninitializedDepth),
    UninitializedImage(OpUninitializedImage),
    ZeroedBuffer(OpZeroedBuffer),
    LoadFile(OpLoadFile),
    EmbeddedFile(OpEmbeddedFile),
    DecodeImage(OpDecodeImage),
    VertexBuffer(OpVertexBuffer),
    IndexBuffer(OpIndexBuffer),
    UniformBuffer(OpUniformBuffer),
    ColorAttachment(OpColorAttachment),
    DepthStencilAttachment(OpDepthStencilAttachment),
    MathExpression(OpMathExpression),
    FloatToText(OpFloatToText),
    TextTemplate(OpTextTemplate),
    ParseFont(OpParseFont),
    ParseString(OpParseString),
    PlainTextToRichText(OpPlainTextToRichText),
    MarkdownToRichText(OpMarkdownToRichText),
    AnimateTextFall(OpAnimateTextFall),
    AnimateTextRotate(OpAnimateTextRotate),
    AnimateTextScale(OpAnimateTextScale),
    ShapeText(OpShapeText),
    GenerateGlyphAtlas(OpGenerateGlyphAtlas),
    TextMesher(OpTextMesher),
    ResizeImage(OpResizeImage),
    ImageSize(OpImageSize),
    ImageSizeComponent(OpImageSizeComponent),
    ImageSizeFromComponents(OpImageSizeFromComponents),
    MultiChannelBufferToImage(OpMultiChannelBufferToImage),
    Convert(OpConvert),
    ConvertTimeToFloat(OpConvertTimeToFloat),
    ConvertFloatToInt(OpConvertFloatToInt),
    Switcher(OpSwitcher),
    OrbitCamera(OpOrbitCamera),
    AudioInput(OpAudioInput),
    Fft(OpFft),
    AudioVolume(OpAudioVolume),
    PerChannel(OpPerChannel),
    Call(OpCall),
    VideoPlayer(OpVideoPlayer),
}

/// `$body` for whichever op `$operation` is, bound to `$op`: the one place
/// every variant is listed for running an op, so a new one cannot be missed.
macro_rules! for_each_operation {
    ($operation:expr, $op:ident => $body:expr) => {
        match $operation {
            Operation::RenderPass($op) => $body,
            Operation::ComputePass($op) => $body,
            Operation::StateRead($op) => $body,
            Operation::StateWrite($op) => $body,
            Operation::ShaderModule($op) => $body,
            Operation::BindGroupLayout($op) => $body,
            Operation::Sampler($op) => $body,
            Operation::RenderPipeline($op) => $body,
            Operation::ComputePipeline($op) => $body,
            Operation::FlatColorImage($op) => $body,
            Operation::UninitializedDepth($op) => $body,
            Operation::UninitializedImage($op) => $body,
            Operation::ZeroedBuffer($op) => $body,
            Operation::LoadFile($op) => $body,
            Operation::EmbeddedFile($op) => $body,
            Operation::DecodeImage($op) => $body,
            Operation::VertexBuffer($op) => $body,
            Operation::IndexBuffer($op) => $body,
            Operation::UniformBuffer($op) => $body,
            Operation::ColorAttachment($op) => $body,
            Operation::DepthStencilAttachment($op) => $body,
            Operation::MathExpression($op) => $body,
            Operation::FloatToText($op) => $body,
            Operation::TextTemplate($op) => $body,
            Operation::ParseFont($op) => $body,
            Operation::ParseString($op) => $body,
            Operation::PlainTextToRichText($op) => $body,
            Operation::MarkdownToRichText($op) => $body,
            Operation::AnimateTextFall($op) => $body,
            Operation::AnimateTextRotate($op) => $body,
            Operation::AnimateTextScale($op) => $body,
            Operation::ShapeText($op) => $body,
            Operation::GenerateGlyphAtlas($op) => $body,
            Operation::TextMesher($op) => $body,
            Operation::ResizeImage($op) => $body,
            Operation::ImageSize($op) => $body,
            Operation::ImageSizeComponent($op) => $body,
            Operation::ImageSizeFromComponents($op) => $body,
            Operation::MultiChannelBufferToImage($op) => $body,
            Operation::Convert($op) => $body,
            Operation::ConvertTimeToFloat($op) => $body,
            Operation::ConvertFloatToInt($op) => $body,
            Operation::Switcher($op) => $body,
            Operation::OrbitCamera($op) => $body,
            Operation::AudioInput($op) => $body,
            Operation::Fft($op) => $body,
            Operation::AudioVolume($op) => $body,
            Operation::PerChannel($op) => $body,
            Operation::Call($op) => $body,
            Operation::VideoPlayer($op) => $body,
        }
    };
}

impl Operation {
    /// Runs the op: what the runtime calls. See [`Execute::execute`].
    pub fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        for_each_operation!(self, op => op.execute(ctx))
    }

    /// What errors and GPU objects name the op by. See [`Execute::label`].
    pub fn display_label(&self) -> &str {
        for_each_operation!(self, op => op.label())
    }

    /// Whether this build can run the op: checked when a module is loaded,
    /// so it fails at instantiation rather than mid-show.
    pub fn verify_supported(&self) -> Result<()> {
        match self {
            Operation::VideoPlayer(_) => video_player_unsupported().map_or(Ok(()), Err),
            // Every other op runs wherever the runtime does.
            _ => Ok(()),
        }
    }

    /// The label the author gave the op, if any.
    pub fn user_label(&self) -> Option<&str> {
        match self {
            Operation::RenderPass(op) => op.label.as_deref(),
            Operation::ComputePass(op) => op.label.as_deref(),
            Operation::StateRead(_) => None,
            Operation::StateWrite(_) => None,
            Operation::ShaderModule(op) => op.label.as_deref(),
            Operation::BindGroupLayout(op) => op.label.as_deref(),
            Operation::Sampler(op) => op.label.as_deref(),
            Operation::RenderPipeline(op) => op.label.as_deref(),
            Operation::ComputePipeline(op) => op.label.as_deref(),
            Operation::FlatColorImage(op) => op.label.as_deref(),
            Operation::UninitializedDepth(op) => op.label.as_deref(),
            Operation::UninitializedImage(op) => op.label.as_deref(),
            Operation::ZeroedBuffer(op) => op.label.as_deref(),
            Operation::LoadFile(op) => op.label.as_deref(),
            Operation::EmbeddedFile(op) => op.label.as_deref(),
            Operation::DecodeImage(op) => op.label.as_deref(),
            Operation::VertexBuffer(op) => op.label.as_deref(),
            Operation::IndexBuffer(op) => op.label.as_deref(),
            Operation::UniformBuffer(op) => op.label.as_deref(),
            Operation::ColorAttachment(op) => op.label.as_deref(),
            Operation::DepthStencilAttachment(op) => op.label.as_deref(),
            Operation::MathExpression(op) => op.label.as_deref(),
            Operation::FloatToText(op) => op.label.as_deref(),
            Operation::TextTemplate(op) => op.label.as_deref(),
            Operation::ParseFont(op) => op.label.as_deref(),
            Operation::ParseString(op) => op.label.as_deref(),
            Operation::PlainTextToRichText(op) => op.label.as_deref(),
            Operation::MarkdownToRichText(op) => op.label.as_deref(),
            Operation::AnimateTextFall(op) => op.label.as_deref(),
            Operation::AnimateTextRotate(op) => op.label.as_deref(),
            Operation::AnimateTextScale(op) => op.label.as_deref(),
            Operation::ShapeText(op) => op.label.as_deref(),
            Operation::GenerateGlyphAtlas(op) => op.label.as_deref(),
            Operation::TextMesher(op) => op.label.as_deref(),
            Operation::ResizeImage(op) => op.label.as_deref(),
            Operation::ImageSize(op) => op.label.as_deref(),
            Operation::ImageSizeComponent(op) => op.label.as_deref(),
            Operation::ImageSizeFromComponents(op) => op.label.as_deref(),
            Operation::MultiChannelBufferToImage(op) => op.label.as_deref(),
            Operation::Convert(op) => op.label.as_deref(),
            Operation::ConvertTimeToFloat(op) => op.label.as_deref(),
            Operation::ConvertFloatToInt(op) => op.label.as_deref(),
            Operation::Switcher(op) => op.label.as_deref(),
            Operation::OrbitCamera(op) => op.label.as_deref(),
            Operation::AudioInput(op) => op.label.as_deref(),
            Operation::Fft(op) => op.label.as_deref(),
            Operation::AudioVolume(op) => op.label.as_deref(),
            Operation::PerChannel(op) => op.label.as_deref(),
            Operation::Call(op) => op.label.as_deref(),
            Operation::VideoPlayer(op) => op.label.as_deref(),
        }
    }

    /// The function each of the op's call slots runs: the one place that
    /// says it. Executing and planning only choose which slots run. A state
    /// read's initial is declared by `function`, the op's
    /// (`229-State Across Recompiles.md`).
    pub fn call_slots(&self, function: &Function) -> Result<CallSlots> {
        Ok(match self {
            Operation::Switcher(op) => CallSlots::Fixed(
                op.scenes
                    .iter()
                    .copied()
                    .chain(op.transition.as_ref().map(|transition| transition.function))
                    .collect(),
            ),
            Operation::PerChannel(op) => CallSlots::Repeated(op.body),
            Operation::Call(op) => CallSlots::Fixed(vec![op.function]),
            Operation::StateRead(op) => CallSlots::Fixed(vec![function.state(op.id)?.initial]),
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::StateWrite(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
            | Operation::ZeroedBuffer(_)
            | Operation::LoadFile(_)
            | Operation::EmbeddedFile(_)
            | Operation::DecodeImage(_)
            | Operation::VertexBuffer(_)
            | Operation::IndexBuffer(_)
            | Operation::UniformBuffer(_)
            | Operation::ColorAttachment(_)
            | Operation::DepthStencilAttachment(_)
            | Operation::MathExpression(_)
            | Operation::FloatToText(_)
            | Operation::TextTemplate(_)
            | Operation::ParseFont(_)
            | Operation::ParseString(_)
            | Operation::PlainTextToRichText(_)
            | Operation::MarkdownToRichText(_)
            | Operation::AnimateTextFall(_)
            | Operation::AnimateTextRotate(_)
            | Operation::AnimateTextScale(_)
            | Operation::ShapeText(_)
            | Operation::GenerateGlyphAtlas(_)
            | Operation::TextMesher(_)
            | Operation::ResizeImage(_)
            | Operation::ImageSize(_)
            | Operation::ImageSizeComponent(_)
            | Operation::ImageSizeFromComponents(_)
            | Operation::MultiChannelBufferToImage(_)
            | Operation::Convert(_)
            | Operation::ConvertTimeToFloat(_)
            | Operation::ConvertFloatToInt(_)
            | Operation::OrbitCamera(_)
            | Operation::AudioInput(_)
            | Operation::Fft(_)
            | Operation::AudioVolume(_)
            | Operation::VideoPlayer(_) => CallSlots::None,
        })
    }

    /// Every input pin's producer, in pin order. The single source of truth for
    /// an op's inputs - drives both the key pass (`graph/key_pass.rs`) and the
    /// executor's reachability (via `input_operations`). `Source` references
    /// included; the op resolves each by `OutputPinRef`. See
    /// `98-Pure Operations and Derived Versioning.md`.
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        for_each_operation!(self, op => op.inputs())
    }

    /// Distinct upstream operations this op reads. Drives the executor's
    /// reachability walk. `Source` references are not operations. Order is
    /// irrelevant - ops resolve pins by `OutputPinRef`.
    pub fn input_operations(&self) -> Vec<OpIndex> {
        let mut deps = Vec::new();
        for from in self.inputs() {
            if let OutputPinRef::Operation { op, .. } = from
                && !deps.contains(&op)
            {
                deps.push(op);
            }
        }
        deps
    }

    /// Whether the op's output is always a call's, which the callee keeps:
    /// publishing it too would keep one output twice. A switcher and a
    /// state read output a call's only sometimes (a transition blends, a
    /// read of a written value calls nothing), so they publish theirs.
    pub fn is_callee_output(&self) -> bool {
        match self {
            Operation::Call(_) => true,
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::StateRead(_)
            | Operation::StateWrite(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
            | Operation::ZeroedBuffer(_)
            | Operation::LoadFile(_)
            | Operation::EmbeddedFile(_)
            | Operation::DecodeImage(_)
            | Operation::VertexBuffer(_)
            | Operation::IndexBuffer(_)
            | Operation::UniformBuffer(_)
            | Operation::ColorAttachment(_)
            | Operation::DepthStencilAttachment(_)
            | Operation::MathExpression(_)
            | Operation::FloatToText(_)
            | Operation::TextTemplate(_)
            | Operation::ParseFont(_)
            | Operation::ParseString(_)
            | Operation::PlainTextToRichText(_)
            | Operation::MarkdownToRichText(_)
            | Operation::AnimateTextFall(_)
            | Operation::AnimateTextRotate(_)
            | Operation::AnimateTextScale(_)
            | Operation::ShapeText(_)
            | Operation::GenerateGlyphAtlas(_)
            | Operation::TextMesher(_)
            | Operation::ResizeImage(_)
            | Operation::ImageSize(_)
            | Operation::ImageSizeComponent(_)
            | Operation::ImageSizeFromComponents(_)
            | Operation::MultiChannelBufferToImage(_)
            | Operation::Convert(_)
            | Operation::ConvertTimeToFloat(_)
            | Operation::ConvertFloatToInt(_)
            | Operation::Switcher(_)
            | Operation::OrbitCamera(_)
            | Operation::AudioInput(_)
            | Operation::Fft(_)
            | Operation::AudioVolume(_)
            | Operation::PerChannel(_)
            | Operation::VideoPlayer(_) => false,
        }
    }

    /// Whether the op is a root of a pull though nothing reads it: it writes
    /// something a later pull reads.
    pub fn is_sink(&self) -> bool {
        match self {
            Operation::StateWrite(_) => true,
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::StateRead(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
            | Operation::ZeroedBuffer(_)
            | Operation::LoadFile(_)
            | Operation::EmbeddedFile(_)
            | Operation::DecodeImage(_)
            | Operation::VertexBuffer(_)
            | Operation::IndexBuffer(_)
            | Operation::UniformBuffer(_)
            | Operation::ColorAttachment(_)
            | Operation::DepthStencilAttachment(_)
            | Operation::MathExpression(_)
            | Operation::FloatToText(_)
            | Operation::TextTemplate(_)
            | Operation::ParseFont(_)
            | Operation::ParseString(_)
            | Operation::PlainTextToRichText(_)
            | Operation::MarkdownToRichText(_)
            | Operation::AnimateTextFall(_)
            | Operation::AnimateTextRotate(_)
            | Operation::AnimateTextScale(_)
            | Operation::ShapeText(_)
            | Operation::GenerateGlyphAtlas(_)
            | Operation::TextMesher(_)
            | Operation::ResizeImage(_)
            | Operation::ImageSize(_)
            | Operation::ImageSizeComponent(_)
            | Operation::ImageSizeFromComponents(_)
            | Operation::MultiChannelBufferToImage(_)
            | Operation::Convert(_)
            | Operation::ConvertTimeToFloat(_)
            | Operation::ConvertFloatToInt(_)
            | Operation::Switcher(_)
            | Operation::OrbitCamera(_)
            | Operation::AudioInput(_)
            | Operation::Fft(_)
            | Operation::AudioVolume(_)
            | Operation::PerChannel(_)
            | Operation::Call(_)
            | Operation::VideoPlayer(_) => false,
        }
    }

    /// Whether the op's work is slow - a file read, a decode, a parse - and
    /// so a job (`OpOutput::Job`), which the key pass asks the pull's jobs
    /// about before anything runs (`228-Async Ops as Jobs.md`).
    pub fn is_job(&self) -> bool {
        match self {
            Operation::LoadFile(_) | Operation::DecodeImage(_) | Operation::ParseFont(_) => true,
            Operation::StateWrite(_)
            | Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::StateRead(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
            | Operation::ZeroedBuffer(_)
            | Operation::EmbeddedFile(_)
            | Operation::VertexBuffer(_)
            | Operation::IndexBuffer(_)
            | Operation::UniformBuffer(_)
            | Operation::ColorAttachment(_)
            | Operation::DepthStencilAttachment(_)
            | Operation::MathExpression(_)
            | Operation::FloatToText(_)
            | Operation::TextTemplate(_)
            | Operation::ParseString(_)
            | Operation::PlainTextToRichText(_)
            | Operation::MarkdownToRichText(_)
            | Operation::AnimateTextFall(_)
            | Operation::AnimateTextRotate(_)
            | Operation::AnimateTextScale(_)
            | Operation::ShapeText(_)
            | Operation::GenerateGlyphAtlas(_)
            | Operation::TextMesher(_)
            | Operation::ResizeImage(_)
            | Operation::ImageSize(_)
            | Operation::ImageSizeComponent(_)
            | Operation::ImageSizeFromComponents(_)
            | Operation::MultiChannelBufferToImage(_)
            | Operation::Convert(_)
            | Operation::ConvertTimeToFloat(_)
            | Operation::ConvertFloatToInt(_)
            | Operation::Switcher(_)
            | Operation::OrbitCamera(_)
            | Operation::AudioInput(_)
            | Operation::Fft(_)
            | Operation::AudioVolume(_)
            | Operation::PerChannel(_)
            | Operation::Call(_)
            | Operation::VideoPlayer(_) => false,
        }
    }

    /// What a `Live` pull shows for the op's outputs while they are pending
    /// and it has no previous one: the pull stops a pending input there
    /// rather than passing it on to the op's readers. `None` passes it on,
    /// up to the call's output, which then shows its previous one (`228-Async
    /// Ops as Jobs.md`).
    pub fn placeholder_while_pending(&self) -> Option<Placeholder> {
        match self {
            Operation::DecodeImage(_) => Some(Placeholder::TransparentImage),
            Operation::ParseFont(_) => Some(Placeholder::DefaultFont),
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::StateRead(_)
            | Operation::StateWrite(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
            | Operation::ZeroedBuffer(_)
            | Operation::LoadFile(_)
            | Operation::EmbeddedFile(_)
            | Operation::VertexBuffer(_)
            | Operation::IndexBuffer(_)
            | Operation::UniformBuffer(_)
            | Operation::ColorAttachment(_)
            | Operation::DepthStencilAttachment(_)
            | Operation::MathExpression(_)
            | Operation::FloatToText(_)
            | Operation::TextTemplate(_)
            | Operation::ParseString(_)
            | Operation::PlainTextToRichText(_)
            | Operation::MarkdownToRichText(_)
            | Operation::AnimateTextFall(_)
            | Operation::AnimateTextRotate(_)
            | Operation::AnimateTextScale(_)
            | Operation::ShapeText(_)
            | Operation::GenerateGlyphAtlas(_)
            | Operation::TextMesher(_)
            | Operation::ResizeImage(_)
            | Operation::ImageSize(_)
            | Operation::ImageSizeComponent(_)
            | Operation::ImageSizeFromComponents(_)
            | Operation::MultiChannelBufferToImage(_)
            | Operation::Convert(_)
            | Operation::ConvertTimeToFloat(_)
            | Operation::ConvertFloatToInt(_)
            | Operation::Switcher(_)
            | Operation::OrbitCamera(_)
            | Operation::AudioInput(_)
            | Operation::Fft(_)
            | Operation::AudioVolume(_)
            | Operation::PerChannel(_)
            | Operation::Call(_)
            | Operation::VideoPlayer(_) => None,
        }
    }

    /// Whether instantiation may run the op early, when all its inputs are
    /// constants (`LoadedModule::load`'s warm-up, on the instantiating thread):
    /// it reads nothing a frame provides and has no effect beyond its outputs.
    /// The others keep state across frames, read a device, or write somewhere
    /// a later frame reads.
    pub fn is_warmable(&self) -> bool {
        match self {
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
            | Operation::ZeroedBuffer(_)
            | Operation::LoadFile(_)
            | Operation::EmbeddedFile(_)
            | Operation::DecodeImage(_)
            | Operation::VertexBuffer(_)
            | Operation::IndexBuffer(_)
            | Operation::UniformBuffer(_)
            | Operation::ColorAttachment(_)
            | Operation::DepthStencilAttachment(_)
            | Operation::MathExpression(_)
            | Operation::FloatToText(_)
            | Operation::TextTemplate(_)
            | Operation::ParseFont(_)
            | Operation::ParseString(_)
            | Operation::PlainTextToRichText(_)
            | Operation::MarkdownToRichText(_)
            | Operation::AnimateTextFall(_)
            | Operation::AnimateTextRotate(_)
            | Operation::AnimateTextScale(_)
            | Operation::ShapeText(_)
            | Operation::GenerateGlyphAtlas(_)
            | Operation::TextMesher(_)
            | Operation::ResizeImage(_)
            | Operation::ImageSize(_)
            | Operation::ImageSizeComponent(_)
            | Operation::ImageSizeFromComponents(_)
            | Operation::MultiChannelBufferToImage(_)
            | Operation::Convert(_)
            | Operation::ConvertTimeToFloat(_)
            | Operation::ConvertFloatToInt(_)
            | Operation::OrbitCamera(_)
            | Operation::Fft(_)
            | Operation::AudioVolume(_) => true,
            Operation::StateRead(_)
            | Operation::StateWrite(_)
            | Operation::Switcher(_)
            | Operation::AudioInput(_)
            | Operation::PerChannel(_)
            | Operation::Call(_)
            | Operation::VideoPlayer(_) => false,
        }
    }

    /// How much audio the op itself reads, if it reads the audio input. The
    /// functions it calls answer for themselves
    /// (`Module::max_audio_input_duration`).
    pub fn audio_input_duration(&self) -> Option<std::time::Duration> {
        match self {
            Operation::AudioInput(op) => Some(op.input_duration),
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::StateRead(_)
            | Operation::StateWrite(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
            | Operation::ZeroedBuffer(_)
            | Operation::LoadFile(_)
            | Operation::EmbeddedFile(_)
            | Operation::DecodeImage(_)
            | Operation::VertexBuffer(_)
            | Operation::IndexBuffer(_)
            | Operation::UniformBuffer(_)
            | Operation::ColorAttachment(_)
            | Operation::DepthStencilAttachment(_)
            | Operation::MathExpression(_)
            | Operation::FloatToText(_)
            | Operation::TextTemplate(_)
            | Operation::ParseFont(_)
            | Operation::ParseString(_)
            | Operation::PlainTextToRichText(_)
            | Operation::MarkdownToRichText(_)
            | Operation::AnimateTextFall(_)
            | Operation::AnimateTextRotate(_)
            | Operation::AnimateTextScale(_)
            | Operation::ShapeText(_)
            | Operation::GenerateGlyphAtlas(_)
            | Operation::TextMesher(_)
            | Operation::ResizeImage(_)
            | Operation::ImageSize(_)
            | Operation::ImageSizeComponent(_)
            | Operation::ImageSizeFromComponents(_)
            | Operation::MultiChannelBufferToImage(_)
            | Operation::Convert(_)
            | Operation::ConvertTimeToFloat(_)
            | Operation::ConvertFloatToInt(_)
            | Operation::Switcher(_)
            | Operation::OrbitCamera(_)
            | Operation::Fft(_)
            | Operation::AudioVolume(_)
            | Operation::PerChannel(_)
            | Operation::Call(_)
            | Operation::VideoPlayer(_) => None,
        }
    }
}

/// What an op's call slots run (`Operation::call_slots`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallSlots {
    /// The op makes no call.
    None,
    /// One function per slot: a switcher's scenes then its transition, a
    /// call's callee, a state read's initial.
    Fixed(Vec<FunctionId>),
    /// The same function at every slot: a per-channel body, once per
    /// channel.
    Repeated(FunctionId),
}

impl CallSlots {
    /// `None` for a slot the op never calls.
    pub fn function_at(&self, slot: usize) -> Option<FunctionId> {
        match self {
            CallSlots::None => None,
            CallSlots::Fixed(functions) => functions.get(slot).copied(),
            CallSlots::Repeated(function) => Some(*function),
        }
    }

    /// Every function a slot runs.
    pub fn functions(&self) -> Vec<FunctionId> {
        match self {
            CallSlots::None => Vec::new(),
            CallSlots::Fixed(functions) => functions.clone(),
            CallSlots::Repeated(function) => vec![*function],
        }
    }
}
