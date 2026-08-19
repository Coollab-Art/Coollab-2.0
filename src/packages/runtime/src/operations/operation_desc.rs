//! The lowered, executable operation descriptors. `OperationDesc` is the closed
//! opcode set the runtime materializes into live `Op*` operations. Each variant
//! holds its inputs as typed `InputPin`s (the edge lives on the pin); `Source`s
//! and inter-operation edges are referenced via `OutputPinRef`. See
//! `85-IrGraph and OpList.md`.

use crate::operations::prelude::*;

/// One field of a uniform buffer: where its value comes from (`from`) and the
/// byte offset the backend computed for it. See `6-Uniform Buffer as Operation.md`.
#[derive(Debug, Clone)]
pub struct UniformDesc {
    /// Byte offset inside the buffer.
    pub offset: u32,
    pub from: OutputPinRef,
}

pub use super::op_animate_text_fall::OpAnimateTextFallDesc;
pub use super::op_markdown_to_rich_text::OpMarkdownToRichTextDesc;
pub use super::op_per_channel::OpPerChannelDesc;
pub use super::op_plain_text_to_rich_text::OpPlainTextToRichTextDesc;
pub use super::op_render_pass::OpRenderPassDesc;
pub use super::op_render_size::OpRenderSizeDesc;
pub use super::op_resize_image::OpResizeImageDesc;
pub use super::op_switcher::OpSwitcherDesc;

/// The closed opcode set. `GraphInput` and the value sources are `Source`s (not
/// here); subgraphs are inlined away by `lower` (no variant). Each variant
/// materializes into a concrete `Op*` runtime operation.
#[derive(Debug, Clone)]
pub enum OperationDesc {
    // Boxed because OpRenderPassDesc is much larger than the other variants.
    RenderPass(Box<OpRenderPassDesc>),
    FrameHistoryRead(OpFrameHistoryReadDesc),
    FrameHistoryWrite(OpFrameHistoryWriteDesc),
    MakeShader(OpMakeShaderDesc),
    MakeRenderPipeline(OpMakeRenderPipelineDesc),
    FlatColor(OpFlatColorDesc),
    LoadImage(OpLoadImageDesc),
    UniformBuffer(OpUniformBufferDesc),
    RenderSize(OpRenderSizeDesc),
    ResizeImage(OpResizeImageDesc),
    Convert(OpConvertDesc),
    Switcher(OpSwitcherDesc),
    AudioInput(OpAudioInputDesc),
    Fft(OpFftDesc),
    AudioVolume(OpAudioVolumeDesc),
    PerChannel(OpPerChannelDesc),
    VideoPlayer(OpVideoPlayerDesc),

    // Text pipeline
    PlainTextToRichText(OpPlainTextToRichTextDesc),
    MarkdownToRichText(OpMarkdownToRichTextDesc),
    AnimateTextFall(OpAnimateTextFallDesc),
    AnimateTextRotate(OpAnimateTextRotateDesc),
    AnimateTextScale(OpAnimateTextScaleDesc),
    LoadFont(OpLoadFontDesc),
    ShapeText(OpShapeTextDesc),
    GenerateGlyphAtlas(OpGenerateGlyphAtlasDesc),
    ExtractGlyphAtlasImage(OpExtractGlyphAtlasImageDesc),
    RenderText(OpRenderTextDesc),
}

impl OperationDesc {
    pub fn label(&self) -> Option<&str> {
        match self {
            OperationDesc::RenderPass(desc) => desc.label.as_deref(),
            OperationDesc::FrameHistoryRead(_) => None,
            OperationDesc::FrameHistoryWrite(_) => None,
            OperationDesc::MakeShader(desc) => desc.label.as_deref(),
            OperationDesc::MakeRenderPipeline(desc) => desc.label.as_deref(),
            OperationDesc::FlatColor(desc) => desc.label.as_deref(),
            OperationDesc::LoadImage(desc) => desc.label.as_deref(),
            OperationDesc::UniformBuffer(desc) => desc.label.as_deref(),
            OperationDesc::RenderSize(desc) => desc.label.as_deref(),
            OperationDesc::ResizeImage(desc) => desc.label.as_deref(),
            OperationDesc::Convert(desc) => desc.label.as_deref(),
            OperationDesc::Switcher(desc) => desc.label.as_deref(),
            OperationDesc::AudioInput(desc) => desc.label.as_deref(),
            OperationDesc::Fft(desc) => desc.label.as_deref(),
            OperationDesc::AudioVolume(desc) => desc.label.as_deref(),
            OperationDesc::PerChannel(desc) => desc.inner.output_label(),
            OperationDesc::VideoPlayer(desc) => desc.label.as_deref(),
            OperationDesc::PlainTextToRichText(desc) => desc.label.as_deref(),
            OperationDesc::MarkdownToRichText(desc) => desc.label.as_deref(),
            OperationDesc::AnimateTextFall(desc) => desc.label.as_deref(),
            OperationDesc::AnimateTextRotate(desc) => desc.label.as_deref(),
            OperationDesc::AnimateTextScale(desc) => desc.label.as_deref(),
            OperationDesc::LoadFont(desc) => desc.label.as_deref(),
            OperationDesc::ShapeText(desc) => desc.label.as_deref(),
            OperationDesc::GenerateGlyphAtlas(desc) => desc.label.as_deref(),
            OperationDesc::ExtractGlyphAtlasImage(desc) => desc.label.as_deref(),
            OperationDesc::RenderText(desc) => desc.label.as_deref(),
        }
    }

    /// Every input pin's producer, in pin order. The single source of truth for
    /// an op's inputs - drives both the version hash (`ResolveContext`) and the
    /// executor's toposort edges (via `input_operations`). `Source` references
    /// included; the op resolves each by `OutputPinRef`. See
    /// `98-Pure Operations and Derived Versioning.md`.
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        match self {
            OperationDesc::RenderPass(desc) => desc.inputs(),
            OperationDesc::FrameHistoryRead(desc) => desc.inputs(),
            OperationDesc::FrameHistoryWrite(desc) => desc.inputs(),
            OperationDesc::MakeShader(desc) => desc.inputs(),
            OperationDesc::MakeRenderPipeline(desc) => desc.inputs(),
            OperationDesc::FlatColor(desc) => desc.inputs(),
            OperationDesc::LoadImage(desc) => desc.inputs(),
            OperationDesc::UniformBuffer(desc) => desc.inputs(),
            OperationDesc::RenderSize(desc) => desc.inputs(),
            OperationDesc::ResizeImage(desc) => desc.inputs(),
            OperationDesc::Convert(desc) => desc.inputs(),
            OperationDesc::Switcher(desc) => desc.inputs(),
            OperationDesc::AudioInput(desc) => desc.inputs(),
            OperationDesc::Fft(desc) => desc.inputs(),
            OperationDesc::AudioVolume(desc) => desc.inputs(),
            OperationDesc::PerChannel(desc) => desc.inputs(),
            OperationDesc::VideoPlayer(desc) => desc.inputs(),
            OperationDesc::PlainTextToRichText(desc) => desc.inputs(),
            OperationDesc::MarkdownToRichText(desc) => desc.inputs(),
            OperationDesc::AnimateTextFall(desc) => desc.inputs(),
            OperationDesc::AnimateTextRotate(desc) => desc.inputs(),
            OperationDesc::AnimateTextScale(desc) => desc.inputs(),
            OperationDesc::LoadFont(desc) => desc.inputs(),
            OperationDesc::ShapeText(desc) => desc.inputs(),
            OperationDesc::GenerateGlyphAtlas(desc) => desc.inputs(),
            OperationDesc::ExtractGlyphAtlasImage(desc) => desc.inputs(),
            OperationDesc::RenderText(desc) => desc.inputs(),
        }
    }

    /// Distinct upstream operations this op reads. Drives the executor's toposort
    /// edges + per-op gather. `Source` references produce no edge. Order is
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
}
