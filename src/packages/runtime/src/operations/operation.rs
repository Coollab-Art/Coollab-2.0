//! The generated, executable operation descriptors. `Operation` is the closed
//! opcode set the runtime materializes into live `Op*` operations. Each variant
//! holds its inputs as typed `InputPin`s (the edge lives on the pin); `Source`s
//! and inter-operation edges are referenced via `OutputPinRef`. See
//! `85-IrGraph and OpList.md`.

use crate::graph::{Data, GpuContext, Execute};
use crate::operations::prelude::*;
use utils::Result;

pub use super::audio::OpPerChannel;
pub use super::gpu::{
    OpColorAttachment, OpComputePass, OpDepthStencilAttachment, OpIndexBuffer,
    OpRenderPass, OpUninitializedDepth, OpUninitializedImage, OpVertexBuffer,
};
pub use super::image::OpResizeImage;
pub use super::op_switcher::{OpSwitcher, TransitionDesc};
pub use super::text::{
    OpAnimateTextFall, OpAnimateTextRotate, OpAnimateTextScale, OpFloatToText,
    OpGenerateGlyphAtlas, OpMarkdownToRichText, OpParseFont, OpParseString,
    OpPlainTextToRichText, OpShapeText, OpTextMesher, OpTextTemplate,
};
pub use super::value::OpMathExpression;

/// The closed opcode set. `GraphInput` and the value sources are `Source`s (not
/// here); subgraphs are inlined away by `codegen` (no variant). Each variant
/// materializes into a concrete `Op*` runtime operation.
#[derive(Debug, Clone, Hash)]
pub enum Operation {
    // Boxed because OpRenderPass is much larger than the other variants.
    RenderPass(Box<OpRenderPass>),
    ComputePass(Box<OpComputePass>),
    FrameHistoryRead(OpFrameHistoryRead),
    FrameHistoryWrite(OpFrameHistoryWrite),
    ShaderModule(OpShaderModule),
    BindGroupLayout(OpBindGroupLayout),
    BindGroup(OpBindGroup),
    Sampler(OpSampler),
    RenderPipeline(OpRenderPipeline),
    ComputePipeline(OpComputePipeline),
    FlatColorImage(OpFlatColorImage),
    UninitializedDepth(OpUninitializedDepth),
    UninitializedImage(OpUninitializedImage),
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
    VideoPlayer(OpVideoPlayer),
}

/// `$body` for whichever op `$operation` is, bound to `$desc`: the one place
/// every variant is listed for running an op, so a new one cannot be missed.
macro_rules! for_each_operation {
    ($operation:expr, $desc:ident => $body:expr) => {
        match $operation {
            Operation::RenderPass($desc) => $body,
            Operation::ComputePass($desc) => $body,
            Operation::FrameHistoryRead($desc) => $body,
            Operation::FrameHistoryWrite($desc) => $body,
            Operation::ShaderModule($desc) => $body,
            Operation::BindGroupLayout($desc) => $body,
            Operation::BindGroup($desc) => $body,
            Operation::Sampler($desc) => $body,
            Operation::RenderPipeline($desc) => $body,
            Operation::ComputePipeline($desc) => $body,
            Operation::FlatColorImage($desc) => $body,
            Operation::UninitializedDepth($desc) => $body,
            Operation::UninitializedImage($desc) => $body,
            Operation::LoadFile($desc) => $body,
            Operation::EmbeddedFile($desc) => $body,
            Operation::DecodeImage($desc) => $body,
            Operation::VertexBuffer($desc) => $body,
            Operation::IndexBuffer($desc) => $body,
            Operation::UniformBuffer($desc) => $body,
            Operation::ColorAttachment($desc) => $body,
            Operation::DepthStencilAttachment($desc) => $body,
            Operation::MathExpression($desc) => $body,
            Operation::FloatToText($desc) => $body,
            Operation::TextTemplate($desc) => $body,
            Operation::ParseFont($desc) => $body,
            Operation::ParseString($desc) => $body,
            Operation::PlainTextToRichText($desc) => $body,
            Operation::MarkdownToRichText($desc) => $body,
            Operation::AnimateTextFall($desc) => $body,
            Operation::AnimateTextRotate($desc) => $body,
            Operation::AnimateTextScale($desc) => $body,
            Operation::ShapeText($desc) => $body,
            Operation::GenerateGlyphAtlas($desc) => $body,
            Operation::TextMesher($desc) => $body,
            Operation::ResizeImage($desc) => $body,
            Operation::ImageSize($desc) => $body,
            Operation::ImageSizeComponent($desc) => $body,
            Operation::ImageSizeFromComponents($desc) => $body,
            Operation::MultiChannelBufferToImage($desc) => $body,
            Operation::Convert($desc) => $body,
            Operation::ConvertTimeToFloat($desc) => $body,
            Operation::ConvertFloatToInt($desc) => $body,
            Operation::Switcher($desc) => $body,
            Operation::OrbitCamera($desc) => $body,
            Operation::AudioInput($desc) => $body,
            Operation::Fft($desc) => $body,
            Operation::AudioVolume($desc) => $body,
            Operation::PerChannel($desc) => $body,
            Operation::VideoPlayer($desc) => $body,
        }
    };
}

impl Operation {
    /// Runs the op: what the runtime calls. See [`Execute::execute`].
    pub fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        for_each_operation!(self, desc => desc.execute(ctx))
    }

    /// What errors and GPU objects name the op by. See [`Execute::label`].
    pub fn display_label(&self) -> &str {
        for_each_operation!(self, desc => desc.label())
    }
}

impl Operation {
    pub fn label(&self) -> Option<&str> {
        match self {
            Operation::RenderPass(desc) => desc.label.as_deref(),
            Operation::ComputePass(desc) => desc.label.as_deref(),
            Operation::FrameHistoryRead(_) => None,
            Operation::FrameHistoryWrite(_) => None,
            Operation::ShaderModule(desc) => desc.label.as_deref(),
            Operation::BindGroupLayout(desc) => desc.label.as_deref(),
            Operation::BindGroup(desc) => desc.label.as_deref(),
            Operation::Sampler(desc) => desc.label.as_deref(),
            Operation::RenderPipeline(desc) => desc.label.as_deref(),
            Operation::ComputePipeline(desc) => desc.label.as_deref(),
            Operation::FlatColorImage(desc) => desc.label.as_deref(),
            Operation::UninitializedDepth(desc) => desc.label.as_deref(),
            Operation::UninitializedImage(desc) => desc.label.as_deref(),
            Operation::LoadFile(desc) => desc.label.as_deref(),
            Operation::EmbeddedFile(desc) => desc.label.as_deref(),
            Operation::DecodeImage(desc) => desc.label.as_deref(),
            Operation::VertexBuffer(desc) => desc.label.as_deref(),
            Operation::IndexBuffer(desc) => desc.label.as_deref(),
            Operation::UniformBuffer(desc) => desc.label.as_deref(),
            Operation::ColorAttachment(desc) => desc.label.as_deref(),
            Operation::DepthStencilAttachment(desc) => desc.label.as_deref(),
            Operation::MathExpression(desc) => desc.label.as_deref(),
            Operation::FloatToText(desc) => desc.label.as_deref(),
            Operation::TextTemplate(desc) => desc.label.as_deref(),
            Operation::ParseFont(desc) => desc.label.as_deref(),
            Operation::ParseString(desc) => desc.label.as_deref(),
            Operation::PlainTextToRichText(desc) => desc.label.as_deref(),
            Operation::MarkdownToRichText(desc) => desc.label.as_deref(),
            Operation::AnimateTextFall(desc) => desc.label.as_deref(),
            Operation::AnimateTextRotate(desc) => desc.label.as_deref(),
            Operation::AnimateTextScale(desc) => desc.label.as_deref(),
            Operation::ShapeText(desc) => desc.label.as_deref(),
            Operation::GenerateGlyphAtlas(desc) => desc.label.as_deref(),
            Operation::TextMesher(desc) => desc.label.as_deref(),
            Operation::ResizeImage(desc) => desc.label.as_deref(),
            Operation::ImageSize(desc) => desc.label.as_deref(),
            Operation::ImageSizeComponent(desc) => desc.label.as_deref(),
            Operation::ImageSizeFromComponents(desc) => desc.label.as_deref(),
            Operation::MultiChannelBufferToImage(desc) => desc.label.as_deref(),
            Operation::Convert(desc) => desc.label.as_deref(),
            Operation::ConvertTimeToFloat(desc) => desc.label.as_deref(),
            Operation::ConvertFloatToInt(desc) => desc.label.as_deref(),
            Operation::Switcher(desc) => desc.label.as_deref(),
            Operation::OrbitCamera(desc) => desc.label.as_deref(),
            Operation::AudioInput(desc) => desc.label.as_deref(),
            Operation::Fft(desc) => desc.label.as_deref(),
            Operation::AudioVolume(desc) => desc.label.as_deref(),
            Operation::PerChannel(desc) => desc.label.as_deref(),
            Operation::VideoPlayer(desc) => desc.label.as_deref(),
        }
    }

    /// The functions this op calls - a *gated* container's body, which
    /// `compile` produced separately. Every other op calls none.
    pub fn called_functions(&self) -> Vec<FunctionId> {
        match self {
            Operation::Switcher(desc) => desc
                .scenes
                .iter()
                .copied()
                .chain(desc.transition.as_ref().map(|transition| transition.function))
                .collect(),
            Operation::FrameHistoryRead(desc) => vec![desc.fallback],
            Operation::PerChannel(desc) => vec![desc.inner],
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::FrameHistoryWrite(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::BindGroup(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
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
            | Operation::VideoPlayer(_) => vec![],
        }
    }

    /// Every input pin's producer, in pin order. The single source of truth for
    /// an op's inputs - drives both the key pass (`graph/key_pass.rs`) and the
    /// executor's reachability (via `input_operations`). `Source` references
    /// included; the op resolves each by `OutputPinRef`. See
    /// `98-Pure Operations and Derived Versioning.md`.
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        match self {
            Operation::RenderPass(desc) => desc.inputs(),
            Operation::ComputePass(desc) => desc.inputs(),
            Operation::FrameHistoryRead(desc) => desc.inputs(),
            Operation::FrameHistoryWrite(desc) => desc.inputs(),
            Operation::ShaderModule(desc) => desc.inputs(),
            Operation::BindGroupLayout(desc) => desc.inputs(),
            Operation::BindGroup(desc) => desc.inputs(),
            Operation::Sampler(desc) => desc.inputs(),
            Operation::RenderPipeline(desc) => desc.inputs(),
            Operation::ComputePipeline(desc) => desc.inputs(),
            Operation::FlatColorImage(op) => op.inputs(),
            Operation::UninitializedDepth(op) => op.inputs(),
            Operation::UninitializedImage(op) => op.inputs(),
            Operation::LoadFile(desc) => desc.inputs(),
            Operation::EmbeddedFile(desc) => desc.inputs(),
            Operation::DecodeImage(desc) => desc.inputs(),
            Operation::VertexBuffer(desc) => desc.inputs(),
            Operation::IndexBuffer(desc) => desc.inputs(),
            Operation::UniformBuffer(desc) => desc.inputs(),
            Operation::ColorAttachment(desc) => desc.inputs(),
            Operation::DepthStencilAttachment(desc) => desc.inputs(),
            Operation::MathExpression(desc) => desc.inputs(),
            Operation::FloatToText(desc) => desc.inputs(),
            Operation::TextTemplate(desc) => desc.inputs(),
            Operation::ParseFont(desc) => desc.inputs(),
            Operation::ParseString(desc) => desc.inputs(),
            Operation::PlainTextToRichText(desc) => desc.inputs(),
            Operation::MarkdownToRichText(desc) => desc.inputs(),
            Operation::AnimateTextFall(desc) => desc.inputs(),
            Operation::AnimateTextRotate(desc) => desc.inputs(),
            Operation::AnimateTextScale(desc) => desc.inputs(),
            Operation::ShapeText(desc) => desc.inputs(),
            Operation::GenerateGlyphAtlas(desc) => desc.inputs(),
            Operation::TextMesher(desc) => desc.inputs(),
            Operation::ResizeImage(desc) => desc.inputs(),
            Operation::ImageSize(desc) => desc.inputs(),
            Operation::ImageSizeComponent(desc) => desc.inputs(),
            Operation::ImageSizeFromComponents(desc) => desc.inputs(),
            Operation::MultiChannelBufferToImage(desc) => desc.inputs(),
            Operation::Convert(desc) => desc.inputs(),
            Operation::ConvertTimeToFloat(desc) => desc.inputs(),
            Operation::ConvertFloatToInt(desc) => desc.inputs(),
            Operation::Switcher(desc) => desc.inputs(),
            Operation::OrbitCamera(desc) => desc.inputs(),
            Operation::AudioInput(desc) => desc.inputs(),
            Operation::Fft(desc) => desc.inputs(),
            Operation::AudioVolume(desc) => desc.inputs(),
            Operation::PerChannel(desc) => desc.inputs(),
            Operation::VideoPlayer(desc) => desc.inputs(),
        }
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

    /// Whether the op is a root of a pull though nothing reads it: it writes
    /// something a later pull reads.
    pub fn is_sink(&self) -> bool {
        match self {
            Operation::FrameHistoryWrite(_) => true,
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::FrameHistoryRead(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::BindGroup(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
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
            | Operation::BindGroup(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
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
            Operation::FrameHistoryRead(_)
            | Operation::FrameHistoryWrite(_)
            | Operation::Switcher(_)
            | Operation::AudioInput(_)
            | Operation::PerChannel(_)
            | Operation::VideoPlayer(_) => false,
        }
    }

    /// How much audio the op itself reads, if it reads the audio input. Its
    /// nested functions answer for themselves
    /// (`Function::max_audio_input_duration`).
    pub fn audio_input_duration(&self) -> Option<std::time::Duration> {
        match self {
            Operation::AudioInput(desc) => Some(desc.input_duration),
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::FrameHistoryRead(_)
            | Operation::FrameHistoryWrite(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::BindGroup(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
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
            | Operation::VideoPlayer(_) => None,
        }
    }
}
