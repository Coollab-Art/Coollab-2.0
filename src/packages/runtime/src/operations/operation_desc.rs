//! The generated, executable operation descriptors. `OperationDesc` is the closed
//! opcode set the runtime materializes into live `Op*` operations. Each variant
//! holds its inputs as typed `InputPin`s (the edge lives on the pin); `Source`s
//! and inter-operation edges are referenced via `OutputPinRef`. See
//! `85-IrGraph and OpList.md`.

use crate::graph::{Data, GpuContext, Operation};
use crate::operations::prelude::*;
use utils::Result;

pub use super::audio::OpPerChannelDesc;
pub use super::gpu::{
    OpColorAttachmentDesc, OpComputePassDesc, OpDepthStencilAttachmentDesc, OpIndexBufferDesc,
    OpRenderPassDesc, OpUninitializedDepthDesc, OpUninitializedImageDesc, OpVertexBufferDesc,
};
pub use super::image::OpResizeImageDesc;
pub use super::op_switcher::{OpSwitcherDesc, TransitionDesc};
pub use super::text::{
    OpAnimateTextFallDesc, OpAnimateTextRotateDesc, OpAnimateTextScaleDesc, OpFloatToTextDesc,
    OpGenerateGlyphAtlasDesc, OpMarkdownToRichTextDesc, OpParseFontDesc, OpParseStringDesc,
    OpPlainTextToRichTextDesc, OpShapeTextDesc, OpTextMesherDesc, OpTextTemplateDesc,
};
pub use super::value::OpMathExpressionDesc;

/// The closed opcode set. `GraphInput` and the value sources are `Source`s (not
/// here); subgraphs are inlined away by `codegen` (no variant). Each variant
/// materializes into a concrete `Op*` runtime operation.
#[derive(Debug, Clone, Hash)]
pub enum OperationDesc {
    // Boxed because OpRenderPassDesc is much larger than the other variants.
    RenderPass(Box<OpRenderPassDesc>),
    ComputePass(Box<OpComputePassDesc>),
    FrameHistoryRead(OpFrameHistoryReadDesc),
    FrameHistoryWrite(OpFrameHistoryWriteDesc),
    ShaderModule(OpShaderModuleDesc),
    BindGroupLayout(OpBindGroupLayoutDesc),
    BindGroup(OpBindGroupDesc),
    Sampler(OpSamplerDesc),
    RenderPipeline(OpRenderPipelineDesc),
    ComputePipeline(OpComputePipelineDesc),
    FlatColorImage(OpFlatColorImageDesc),
    UninitializedDepth(OpUninitializedDepthDesc),
    UninitializedImage(OpUninitializedImageDesc),
    LoadFile(OpLoadFileDesc),
    EmbeddedFile(OpEmbeddedFileDesc),
    DecodeImage(OpDecodeImageDesc),
    VertexBuffer(OpVertexBufferDesc),
    IndexBuffer(OpIndexBufferDesc),
    UniformBuffer(OpUniformBufferDesc),
    ColorAttachment(OpColorAttachmentDesc),
    DepthStencilAttachment(OpDepthStencilAttachmentDesc),
    MathExpression(OpMathExpressionDesc),
    FloatToText(OpFloatToTextDesc),
    TextTemplate(OpTextTemplateDesc),
    ParseFont(OpParseFontDesc),
    ParseString(OpParseStringDesc),
    PlainTextToRichText(OpPlainTextToRichTextDesc),
    MarkdownToRichText(OpMarkdownToRichTextDesc),
    AnimateTextFall(OpAnimateTextFallDesc),
    AnimateTextRotate(OpAnimateTextRotateDesc),
    AnimateTextScale(OpAnimateTextScaleDesc),
    ShapeText(OpShapeTextDesc),
    GenerateGlyphAtlas(OpGenerateGlyphAtlasDesc),
    TextMesher(OpTextMesherDesc),
    ResizeImage(OpResizeImageDesc),
    ImageSize(OpImageSizeDesc),
    ImageSizeComponent(OpImageSizeComponentDesc),
    ImageSizeFromComponents(OpImageSizeFromComponentsDesc),
    MultiChannelBufferToImage(OpMultiChannelBufferToImageDesc),
    Convert(OpConvertDesc),
    ConvertTimeToFloat(OpConvertTimeToFloatDesc),
    ConvertFloatToInt(OpConvertFloatToIntDesc),
    Switcher(OpSwitcherDesc),
    OrbitCamera(OpOrbitCameraDesc),
    AudioInput(OpAudioInputDesc),
    Fft(OpFftDesc),
    AudioVolume(OpAudioVolumeDesc),
    PerChannel(OpPerChannelDesc),
    VideoPlayer(OpVideoPlayerDesc),
}

/// `$body` for whichever op `$operation` is, bound to `$desc`: the one place
/// every variant is listed for running an op, so a new one cannot be missed.
macro_rules! for_each_operation {
    ($operation:expr, $desc:ident => $body:expr) => {
        match $operation {
            OperationDesc::RenderPass($desc) => $body,
            OperationDesc::ComputePass($desc) => $body,
            OperationDesc::FrameHistoryRead($desc) => $body,
            OperationDesc::FrameHistoryWrite($desc) => $body,
            OperationDesc::ShaderModule($desc) => $body,
            OperationDesc::BindGroupLayout($desc) => $body,
            OperationDesc::BindGroup($desc) => $body,
            OperationDesc::Sampler($desc) => $body,
            OperationDesc::RenderPipeline($desc) => $body,
            OperationDesc::ComputePipeline($desc) => $body,
            OperationDesc::FlatColorImage($desc) => $body,
            OperationDesc::UninitializedDepth($desc) => $body,
            OperationDesc::UninitializedImage($desc) => $body,
            OperationDesc::LoadFile($desc) => $body,
            OperationDesc::EmbeddedFile($desc) => $body,
            OperationDesc::DecodeImage($desc) => $body,
            OperationDesc::VertexBuffer($desc) => $body,
            OperationDesc::IndexBuffer($desc) => $body,
            OperationDesc::UniformBuffer($desc) => $body,
            OperationDesc::ColorAttachment($desc) => $body,
            OperationDesc::DepthStencilAttachment($desc) => $body,
            OperationDesc::MathExpression($desc) => $body,
            OperationDesc::FloatToText($desc) => $body,
            OperationDesc::TextTemplate($desc) => $body,
            OperationDesc::ParseFont($desc) => $body,
            OperationDesc::ParseString($desc) => $body,
            OperationDesc::PlainTextToRichText($desc) => $body,
            OperationDesc::MarkdownToRichText($desc) => $body,
            OperationDesc::AnimateTextFall($desc) => $body,
            OperationDesc::AnimateTextRotate($desc) => $body,
            OperationDesc::AnimateTextScale($desc) => $body,
            OperationDesc::ShapeText($desc) => $body,
            OperationDesc::GenerateGlyphAtlas($desc) => $body,
            OperationDesc::TextMesher($desc) => $body,
            OperationDesc::ResizeImage($desc) => $body,
            OperationDesc::ImageSize($desc) => $body,
            OperationDesc::ImageSizeComponent($desc) => $body,
            OperationDesc::ImageSizeFromComponents($desc) => $body,
            OperationDesc::MultiChannelBufferToImage($desc) => $body,
            OperationDesc::Convert($desc) => $body,
            OperationDesc::ConvertTimeToFloat($desc) => $body,
            OperationDesc::ConvertFloatToInt($desc) => $body,
            OperationDesc::Switcher($desc) => $body,
            OperationDesc::OrbitCamera($desc) => $body,
            OperationDesc::AudioInput($desc) => $body,
            OperationDesc::Fft($desc) => $body,
            OperationDesc::AudioVolume($desc) => $body,
            OperationDesc::PerChannel($desc) => $body,
            OperationDesc::VideoPlayer($desc) => $body,
        }
    };
}

impl OperationDesc {
    /// Runs the op: what the runtime calls. See [`Operation::execute`].
    pub fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        for_each_operation!(self, desc => desc.execute(ctx))
    }

    /// What errors and GPU objects name the op by. See [`Operation::label`].
    pub fn display_label(&self) -> &str {
        for_each_operation!(self, desc => desc.label())
    }
}

impl OperationDesc {
    pub fn label(&self) -> Option<&str> {
        match self {
            OperationDesc::RenderPass(desc) => desc.label.as_deref(),
            OperationDesc::ComputePass(desc) => desc.label.as_deref(),
            OperationDesc::FrameHistoryRead(_) => None,
            OperationDesc::FrameHistoryWrite(_) => None,
            OperationDesc::ShaderModule(desc) => desc.label.as_deref(),
            OperationDesc::BindGroupLayout(desc) => desc.label.as_deref(),
            OperationDesc::BindGroup(desc) => desc.label.as_deref(),
            OperationDesc::Sampler(desc) => desc.label.as_deref(),
            OperationDesc::RenderPipeline(desc) => desc.label.as_deref(),
            OperationDesc::ComputePipeline(desc) => desc.label.as_deref(),
            OperationDesc::FlatColorImage(desc) => desc.label.as_deref(),
            OperationDesc::UninitializedDepth(desc) => desc.label.as_deref(),
            OperationDesc::UninitializedImage(desc) => desc.label.as_deref(),
            OperationDesc::LoadFile(desc) => desc.label.as_deref(),
            OperationDesc::EmbeddedFile(desc) => desc.label.as_deref(),
            OperationDesc::DecodeImage(desc) => desc.label.as_deref(),
            OperationDesc::VertexBuffer(desc) => desc.label.as_deref(),
            OperationDesc::IndexBuffer(desc) => desc.label.as_deref(),
            OperationDesc::UniformBuffer(desc) => desc.label.as_deref(),
            OperationDesc::ColorAttachment(desc) => desc.label.as_deref(),
            OperationDesc::DepthStencilAttachment(desc) => desc.label.as_deref(),
            OperationDesc::MathExpression(desc) => desc.label.as_deref(),
            OperationDesc::FloatToText(desc) => desc.label.as_deref(),
            OperationDesc::TextTemplate(desc) => desc.label.as_deref(),
            OperationDesc::ParseFont(desc) => desc.label.as_deref(),
            OperationDesc::ParseString(desc) => desc.label.as_deref(),
            OperationDesc::PlainTextToRichText(desc) => desc.label.as_deref(),
            OperationDesc::MarkdownToRichText(desc) => desc.label.as_deref(),
            OperationDesc::AnimateTextFall(desc) => desc.label.as_deref(),
            OperationDesc::AnimateTextRotate(desc) => desc.label.as_deref(),
            OperationDesc::AnimateTextScale(desc) => desc.label.as_deref(),
            OperationDesc::ShapeText(desc) => desc.label.as_deref(),
            OperationDesc::GenerateGlyphAtlas(desc) => desc.label.as_deref(),
            OperationDesc::TextMesher(desc) => desc.label.as_deref(),
            OperationDesc::ResizeImage(desc) => desc.label.as_deref(),
            OperationDesc::ImageSize(desc) => desc.label.as_deref(),
            OperationDesc::ImageSizeComponent(desc) => desc.label.as_deref(),
            OperationDesc::ImageSizeFromComponents(desc) => desc.label.as_deref(),
            OperationDesc::MultiChannelBufferToImage(desc) => desc.label.as_deref(),
            OperationDesc::Convert(desc) => desc.label.as_deref(),
            OperationDesc::ConvertTimeToFloat(desc) => desc.label.as_deref(),
            OperationDesc::ConvertFloatToInt(desc) => desc.label.as_deref(),
            OperationDesc::Switcher(desc) => desc.label.as_deref(),
            OperationDesc::OrbitCamera(desc) => desc.label.as_deref(),
            OperationDesc::AudioInput(desc) => desc.label.as_deref(),
            OperationDesc::Fft(desc) => desc.label.as_deref(),
            OperationDesc::AudioVolume(desc) => desc.label.as_deref(),
            OperationDesc::PerChannel(desc) => desc.label.as_deref(),
            OperationDesc::VideoPlayer(desc) => desc.label.as_deref(),
        }
    }

    /// The functions this op calls - a *gated* container's body, which
    /// `compile` produced separately. Every other op calls none.
    pub fn called_functions(&self) -> Vec<FunctionId> {
        match self {
            OperationDesc::Switcher(desc) => desc
                .scenes
                .iter()
                .copied()
                .chain(desc.transition.as_ref().map(|transition| transition.function))
                .collect(),
            OperationDesc::FrameHistoryRead(desc) => vec![desc.fallback],
            OperationDesc::PerChannel(desc) => vec![desc.inner],
            OperationDesc::RenderPass(_)
            | OperationDesc::ComputePass(_)
            | OperationDesc::FrameHistoryWrite(_)
            | OperationDesc::ShaderModule(_)
            | OperationDesc::BindGroupLayout(_)
            | OperationDesc::BindGroup(_)
            | OperationDesc::Sampler(_)
            | OperationDesc::RenderPipeline(_)
            | OperationDesc::ComputePipeline(_)
            | OperationDesc::FlatColorImage(_)
            | OperationDesc::UninitializedDepth(_)
            | OperationDesc::UninitializedImage(_)
            | OperationDesc::LoadFile(_)
            | OperationDesc::EmbeddedFile(_)
            | OperationDesc::DecodeImage(_)
            | OperationDesc::VertexBuffer(_)
            | OperationDesc::IndexBuffer(_)
            | OperationDesc::UniformBuffer(_)
            | OperationDesc::ColorAttachment(_)
            | OperationDesc::DepthStencilAttachment(_)
            | OperationDesc::MathExpression(_)
            | OperationDesc::FloatToText(_)
            | OperationDesc::TextTemplate(_)
            | OperationDesc::ParseFont(_)
            | OperationDesc::ParseString(_)
            | OperationDesc::PlainTextToRichText(_)
            | OperationDesc::MarkdownToRichText(_)
            | OperationDesc::AnimateTextFall(_)
            | OperationDesc::AnimateTextRotate(_)
            | OperationDesc::AnimateTextScale(_)
            | OperationDesc::ShapeText(_)
            | OperationDesc::GenerateGlyphAtlas(_)
            | OperationDesc::TextMesher(_)
            | OperationDesc::ResizeImage(_)
            | OperationDesc::ImageSize(_)
            | OperationDesc::ImageSizeComponent(_)
            | OperationDesc::ImageSizeFromComponents(_)
            | OperationDesc::MultiChannelBufferToImage(_)
            | OperationDesc::Convert(_)
            | OperationDesc::ConvertTimeToFloat(_)
            | OperationDesc::ConvertFloatToInt(_)
            | OperationDesc::OrbitCamera(_)
            | OperationDesc::AudioInput(_)
            | OperationDesc::Fft(_)
            | OperationDesc::AudioVolume(_)
            | OperationDesc::VideoPlayer(_) => vec![],
        }
    }

    /// Every input pin's producer, in pin order. The single source of truth for
    /// an op's inputs - drives both the key pass (`graph/key_pass.rs`) and the
    /// executor's reachability (via `input_operations`). `Source` references
    /// included; the op resolves each by `OutputPinRef`. See
    /// `98-Pure Operations and Derived Versioning.md`.
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        match self {
            OperationDesc::RenderPass(desc) => desc.inputs(),
            OperationDesc::ComputePass(desc) => desc.inputs(),
            OperationDesc::FrameHistoryRead(desc) => desc.inputs(),
            OperationDesc::FrameHistoryWrite(desc) => desc.inputs(),
            OperationDesc::ShaderModule(desc) => desc.inputs(),
            OperationDesc::BindGroupLayout(desc) => desc.inputs(),
            OperationDesc::BindGroup(desc) => desc.inputs(),
            OperationDesc::Sampler(desc) => desc.inputs(),
            OperationDesc::RenderPipeline(desc) => desc.inputs(),
            OperationDesc::ComputePipeline(desc) => desc.inputs(),
            OperationDesc::FlatColorImage(op) => op.inputs(),
            OperationDesc::UninitializedDepth(op) => op.inputs(),
            OperationDesc::UninitializedImage(op) => op.inputs(),
            OperationDesc::LoadFile(desc) => desc.inputs(),
            OperationDesc::EmbeddedFile(desc) => desc.inputs(),
            OperationDesc::DecodeImage(desc) => desc.inputs(),
            OperationDesc::VertexBuffer(desc) => desc.inputs(),
            OperationDesc::IndexBuffer(desc) => desc.inputs(),
            OperationDesc::UniformBuffer(desc) => desc.inputs(),
            OperationDesc::ColorAttachment(desc) => desc.inputs(),
            OperationDesc::DepthStencilAttachment(desc) => desc.inputs(),
            OperationDesc::MathExpression(desc) => desc.inputs(),
            OperationDesc::FloatToText(desc) => desc.inputs(),
            OperationDesc::TextTemplate(desc) => desc.inputs(),
            OperationDesc::ParseFont(desc) => desc.inputs(),
            OperationDesc::ParseString(desc) => desc.inputs(),
            OperationDesc::PlainTextToRichText(desc) => desc.inputs(),
            OperationDesc::MarkdownToRichText(desc) => desc.inputs(),
            OperationDesc::AnimateTextFall(desc) => desc.inputs(),
            OperationDesc::AnimateTextRotate(desc) => desc.inputs(),
            OperationDesc::AnimateTextScale(desc) => desc.inputs(),
            OperationDesc::ShapeText(desc) => desc.inputs(),
            OperationDesc::GenerateGlyphAtlas(desc) => desc.inputs(),
            OperationDesc::TextMesher(desc) => desc.inputs(),
            OperationDesc::ResizeImage(desc) => desc.inputs(),
            OperationDesc::ImageSize(desc) => desc.inputs(),
            OperationDesc::ImageSizeComponent(desc) => desc.inputs(),
            OperationDesc::ImageSizeFromComponents(desc) => desc.inputs(),
            OperationDesc::MultiChannelBufferToImage(desc) => desc.inputs(),
            OperationDesc::Convert(desc) => desc.inputs(),
            OperationDesc::ConvertTimeToFloat(desc) => desc.inputs(),
            OperationDesc::ConvertFloatToInt(desc) => desc.inputs(),
            OperationDesc::Switcher(desc) => desc.inputs(),
            OperationDesc::OrbitCamera(desc) => desc.inputs(),
            OperationDesc::AudioInput(desc) => desc.inputs(),
            OperationDesc::Fft(desc) => desc.inputs(),
            OperationDesc::AudioVolume(desc) => desc.inputs(),
            OperationDesc::PerChannel(desc) => desc.inputs(),
            OperationDesc::VideoPlayer(desc) => desc.inputs(),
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
            OperationDesc::FrameHistoryWrite(_) => true,
            OperationDesc::RenderPass(_)
            | OperationDesc::ComputePass(_)
            | OperationDesc::FrameHistoryRead(_)
            | OperationDesc::ShaderModule(_)
            | OperationDesc::BindGroupLayout(_)
            | OperationDesc::BindGroup(_)
            | OperationDesc::Sampler(_)
            | OperationDesc::RenderPipeline(_)
            | OperationDesc::ComputePipeline(_)
            | OperationDesc::FlatColorImage(_)
            | OperationDesc::UninitializedDepth(_)
            | OperationDesc::UninitializedImage(_)
            | OperationDesc::LoadFile(_)
            | OperationDesc::EmbeddedFile(_)
            | OperationDesc::DecodeImage(_)
            | OperationDesc::VertexBuffer(_)
            | OperationDesc::IndexBuffer(_)
            | OperationDesc::UniformBuffer(_)
            | OperationDesc::ColorAttachment(_)
            | OperationDesc::DepthStencilAttachment(_)
            | OperationDesc::MathExpression(_)
            | OperationDesc::FloatToText(_)
            | OperationDesc::TextTemplate(_)
            | OperationDesc::ParseFont(_)
            | OperationDesc::ParseString(_)
            | OperationDesc::PlainTextToRichText(_)
            | OperationDesc::MarkdownToRichText(_)
            | OperationDesc::AnimateTextFall(_)
            | OperationDesc::AnimateTextRotate(_)
            | OperationDesc::AnimateTextScale(_)
            | OperationDesc::ShapeText(_)
            | OperationDesc::GenerateGlyphAtlas(_)
            | OperationDesc::TextMesher(_)
            | OperationDesc::ResizeImage(_)
            | OperationDesc::ImageSize(_)
            | OperationDesc::ImageSizeComponent(_)
            | OperationDesc::ImageSizeFromComponents(_)
            | OperationDesc::MultiChannelBufferToImage(_)
            | OperationDesc::Convert(_)
            | OperationDesc::ConvertTimeToFloat(_)
            | OperationDesc::ConvertFloatToInt(_)
            | OperationDesc::Switcher(_)
            | OperationDesc::OrbitCamera(_)
            | OperationDesc::AudioInput(_)
            | OperationDesc::Fft(_)
            | OperationDesc::AudioVolume(_)
            | OperationDesc::PerChannel(_)
            | OperationDesc::VideoPlayer(_) => false,
        }
    }

    /// Whether instantiation may run the op early, when all its inputs are
    /// constants (`RtFunction::new`'s warm-up, on the instantiating thread):
    /// it reads nothing a frame provides and has no effect beyond its outputs.
    /// The others keep state across frames, read a device, or write somewhere
    /// a later frame reads.
    pub fn is_warmable(&self) -> bool {
        match self {
            OperationDesc::RenderPass(_)
            | OperationDesc::ComputePass(_)
            | OperationDesc::ShaderModule(_)
            | OperationDesc::BindGroupLayout(_)
            | OperationDesc::BindGroup(_)
            | OperationDesc::Sampler(_)
            | OperationDesc::RenderPipeline(_)
            | OperationDesc::ComputePipeline(_)
            | OperationDesc::FlatColorImage(_)
            | OperationDesc::UninitializedDepth(_)
            | OperationDesc::UninitializedImage(_)
            | OperationDesc::LoadFile(_)
            | OperationDesc::EmbeddedFile(_)
            | OperationDesc::DecodeImage(_)
            | OperationDesc::VertexBuffer(_)
            | OperationDesc::IndexBuffer(_)
            | OperationDesc::UniformBuffer(_)
            | OperationDesc::ColorAttachment(_)
            | OperationDesc::DepthStencilAttachment(_)
            | OperationDesc::MathExpression(_)
            | OperationDesc::FloatToText(_)
            | OperationDesc::TextTemplate(_)
            | OperationDesc::ParseFont(_)
            | OperationDesc::ParseString(_)
            | OperationDesc::PlainTextToRichText(_)
            | OperationDesc::MarkdownToRichText(_)
            | OperationDesc::AnimateTextFall(_)
            | OperationDesc::AnimateTextRotate(_)
            | OperationDesc::AnimateTextScale(_)
            | OperationDesc::ShapeText(_)
            | OperationDesc::GenerateGlyphAtlas(_)
            | OperationDesc::TextMesher(_)
            | OperationDesc::ResizeImage(_)
            | OperationDesc::ImageSize(_)
            | OperationDesc::ImageSizeComponent(_)
            | OperationDesc::ImageSizeFromComponents(_)
            | OperationDesc::MultiChannelBufferToImage(_)
            | OperationDesc::Convert(_)
            | OperationDesc::ConvertTimeToFloat(_)
            | OperationDesc::ConvertFloatToInt(_)
            | OperationDesc::OrbitCamera(_)
            | OperationDesc::Fft(_)
            | OperationDesc::AudioVolume(_) => true,
            OperationDesc::FrameHistoryRead(_)
            | OperationDesc::FrameHistoryWrite(_)
            | OperationDesc::Switcher(_)
            | OperationDesc::AudioInput(_)
            | OperationDesc::PerChannel(_)
            | OperationDesc::VideoPlayer(_) => false,
        }
    }

    /// How much audio the op itself reads, if it reads the audio input. Its
    /// nested functions answer for themselves
    /// (`RtFunctionDesc::max_audio_input_duration`).
    pub fn audio_input_duration(&self) -> Option<std::time::Duration> {
        match self {
            OperationDesc::AudioInput(desc) => Some(desc.input_duration),
            OperationDesc::RenderPass(_)
            | OperationDesc::ComputePass(_)
            | OperationDesc::FrameHistoryRead(_)
            | OperationDesc::FrameHistoryWrite(_)
            | OperationDesc::ShaderModule(_)
            | OperationDesc::BindGroupLayout(_)
            | OperationDesc::BindGroup(_)
            | OperationDesc::Sampler(_)
            | OperationDesc::RenderPipeline(_)
            | OperationDesc::ComputePipeline(_)
            | OperationDesc::FlatColorImage(_)
            | OperationDesc::UninitializedDepth(_)
            | OperationDesc::UninitializedImage(_)
            | OperationDesc::LoadFile(_)
            | OperationDesc::EmbeddedFile(_)
            | OperationDesc::DecodeImage(_)
            | OperationDesc::VertexBuffer(_)
            | OperationDesc::IndexBuffer(_)
            | OperationDesc::UniformBuffer(_)
            | OperationDesc::ColorAttachment(_)
            | OperationDesc::DepthStencilAttachment(_)
            | OperationDesc::MathExpression(_)
            | OperationDesc::FloatToText(_)
            | OperationDesc::TextTemplate(_)
            | OperationDesc::ParseFont(_)
            | OperationDesc::ParseString(_)
            | OperationDesc::PlainTextToRichText(_)
            | OperationDesc::MarkdownToRichText(_)
            | OperationDesc::AnimateTextFall(_)
            | OperationDesc::AnimateTextRotate(_)
            | OperationDesc::AnimateTextScale(_)
            | OperationDesc::ShapeText(_)
            | OperationDesc::GenerateGlyphAtlas(_)
            | OperationDesc::TextMesher(_)
            | OperationDesc::ResizeImage(_)
            | OperationDesc::ImageSize(_)
            | OperationDesc::ImageSizeComponent(_)
            | OperationDesc::ImageSizeFromComponents(_)
            | OperationDesc::MultiChannelBufferToImage(_)
            | OperationDesc::Convert(_)
            | OperationDesc::ConvertTimeToFloat(_)
            | OperationDesc::ConvertFloatToInt(_)
            | OperationDesc::Switcher(_)
            | OperationDesc::OrbitCamera(_)
            | OperationDesc::Fft(_)
            | OperationDesc::AudioVolume(_)
            | OperationDesc::PerChannel(_)
            | OperationDesc::VideoPlayer(_) => None,
        }
    }
}
