//! The generated, executable ops. `Operation` is the closed opcode set, one
//! variant per `Op*` struct, run through `Execute` or, for a job, through
//! `ExecuteJob`; each kind answers its `Traits` in its own file. Each variant
//! holds its inputs as typed `InputPin`s (the edge lives on the pin); `Source`s
//! and inter-operation edges are referenced via `OutputPinRef`. See
//! `85-IrGraph and OpList.md`.

use crate::graph::{Execute, ExecuteJob, KeyKind, OpTraits};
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
pub use super::op_match_option::{NoneWarning, OpMatchOption};
pub use super::op_switcher::{OpSwitcher, Transition};
pub use super::text::{
    OpAnimateTextFall, OpAnimateTextRotate, OpAnimateTextScale, OpDefaultFont, OpFloatToText,
    OpGenerateGlyphAtlas, OpMarkdownToRichText, OpParseFont, OpParseString, OpPlainTextToRichText,
    OpShapeText, OpTextMesher, OpTextTemplate,
};
pub use super::value::OpMathExpression;

/// The closed opcode set. `GraphInput` and the value sources are `Source`s (not
/// here); subgraphs are inlined away by `codegen` (no variant), and a gated
/// body is a function an op calls. Each variant holds one `Op*` struct, run
/// through `Execute`.
#[derive(Debug, Clone, Hash, strum::IntoStaticStr)]
#[strum(serialize_all = "title_case")]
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
    DefaultFont(OpDefaultFont),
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
    #[strum(serialize = "FFT")]
    Fft(OpFft),
    AudioVolume(OpAudioVolume),
    PerChannel(OpPerChannel),
    Call(OpCall),
    MatchOption(OpMatchOption),
    VideoPlayer(OpVideoPlayer),
}

/// `$body` for whichever op `$operation` is, bound to `$op`: what an op says
/// in its own file, the same for every kind. Running it goes through
/// `Operation::runs_as`, which lists the job kinds apart.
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
            Operation::DefaultFont($op) => $body,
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
            Operation::MatchOption($op) => $body,
            Operation::VideoPlayer($op) => $body,
        }
    };
}

impl Operation {
    /// How the op runs: the one place job ops are listed apart, so which
    /// trait a kind implements is what makes it a job.
    pub(crate) fn runs_as(&self) -> RunsAs<'_> {
        match self {
            Operation::LoadFile(op) => RunsAs::Job(op),
            Operation::DecodeImage(op) => RunsAs::Job(op),
            Operation::ParseFont(op) => RunsAs::Job(op),
            Operation::RenderPass(op) => RunsAs::Inline(&**op),
            Operation::ComputePass(op) => RunsAs::Inline(&**op),
            Operation::StateRead(op) => RunsAs::Inline(op),
            Operation::StateWrite(op) => RunsAs::Inline(op),
            Operation::ShaderModule(op) => RunsAs::Inline(op),
            Operation::BindGroupLayout(op) => RunsAs::Inline(op),
            Operation::Sampler(op) => RunsAs::Inline(op),
            Operation::RenderPipeline(op) => RunsAs::Inline(op),
            Operation::ComputePipeline(op) => RunsAs::Inline(op),
            Operation::FlatColorImage(op) => RunsAs::Inline(op),
            Operation::UninitializedDepth(op) => RunsAs::Inline(op),
            Operation::UninitializedImage(op) => RunsAs::Inline(op),
            Operation::ZeroedBuffer(op) => RunsAs::Inline(op),
            Operation::EmbeddedFile(op) => RunsAs::Inline(op),
            Operation::VertexBuffer(op) => RunsAs::Inline(op),
            Operation::IndexBuffer(op) => RunsAs::Inline(op),
            Operation::UniformBuffer(op) => RunsAs::Inline(op),
            Operation::ColorAttachment(op) => RunsAs::Inline(op),
            Operation::DepthStencilAttachment(op) => RunsAs::Inline(op),
            Operation::MathExpression(op) => RunsAs::Inline(op),
            Operation::FloatToText(op) => RunsAs::Inline(op),
            Operation::TextTemplate(op) => RunsAs::Inline(op),
            Operation::ParseString(op) => RunsAs::Inline(op),
            Operation::PlainTextToRichText(op) => RunsAs::Inline(op),
            Operation::MarkdownToRichText(op) => RunsAs::Inline(op),
            Operation::AnimateTextFall(op) => RunsAs::Inline(op),
            Operation::AnimateTextRotate(op) => RunsAs::Inline(op),
            Operation::AnimateTextScale(op) => RunsAs::Inline(op),
            Operation::ShapeText(op) => RunsAs::Inline(op),
            Operation::GenerateGlyphAtlas(op) => RunsAs::Inline(op),
            Operation::TextMesher(op) => RunsAs::Inline(op),
            Operation::ResizeImage(op) => RunsAs::Inline(op),
            Operation::ImageSize(op) => RunsAs::Inline(op),
            Operation::ImageSizeComponent(op) => RunsAs::Inline(op),
            Operation::ImageSizeFromComponents(op) => RunsAs::Inline(op),
            Operation::MultiChannelBufferToImage(op) => RunsAs::Inline(op),
            Operation::Convert(op) => RunsAs::Inline(op),
            Operation::ConvertTimeToFloat(op) => RunsAs::Inline(op),
            Operation::ConvertFloatToInt(op) => RunsAs::Inline(op),
            Operation::Switcher(op) => RunsAs::Inline(op),
            Operation::OrbitCamera(op) => RunsAs::Inline(op),
            Operation::AudioInput(op) => RunsAs::Inline(op),
            Operation::Fft(op) => RunsAs::Inline(op),
            Operation::AudioVolume(op) => RunsAs::Inline(op),
            Operation::PerChannel(op) => RunsAs::Inline(op),
            Operation::Call(op) => RunsAs::Inline(op),
            Operation::MatchOption(op) => RunsAs::Inline(op),
            Operation::DefaultFont(op) => RunsAs::Inline(op),
            Operation::VideoPlayer(op) => RunsAs::Inline(op),
        }
    }

    /// Whether the op's work is slow, and so a job (`ExecuteJob`).
    pub(crate) fn is_job(&self) -> bool {
        matches!(self.runs_as(), RunsAs::Job(_))
    }

    /// What errors and GPU objects name the op by: the author's label, else
    /// its kind (`Render Pass`).
    pub fn display_label(&self) -> &str {
        self.user_label().unwrap_or_else(|| self.into())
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
        for_each_operation!(self, op => op.label.as_deref())
    }

    /// The function each of the op's call slots runs: the one place that
    /// says it. Executing and predicting only choose which slots run. A
    /// state read's initial is declared by `function`, the op's
    /// (`229-State Across Recompiles.md`).
    pub fn call_slots(&self, function: &Function) -> Result<CallSlots> {
        Ok(match self {
            Operation::Switcher(op) => CallSlots::Fixed(op.slot_functions()),
            Operation::PerChannel(op) => CallSlots::Repeated(op.body),
            // The one slot, `OpCall::FUNCTION_SLOT`.
            Operation::Call(op) => CallSlots::Fixed(vec![op.function]),
            // `OpMatchOption::SOME_SLOT` then `OpMatchOption::NONE_SLOT`.
            Operation::MatchOption(op) => CallSlots::Fixed(op.slot_functions()),
            // The one slot, `OpStateRead::INITIAL_SLOT`.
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
            | Operation::DefaultFont(_)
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

    /// Every input pin's producer, in field order (`InputPins`, derived). The
    /// single source of truth for an op's inputs - drives both the key pass
    /// (`graph/key_pass.rs`) and the executor's reachability (via
    /// `input_operations`). `Source` references included; the op resolves
    /// each by `OutputPinRef`. See `98-Pure Operations and Derived
    /// Versioning.md`.
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        for_each_operation!(self, op => op.inputs())
    }

    /// Distinct upstream operations this op reads. Drives the executor's
    /// reachability walk. `Source` references are not operations. Order is
    /// irrelevant - ops resolve pins by `OutputPinRef`.
    pub fn input_operations(&self) -> Vec<OpIndex> {
        let mut operands = Vec::new();
        for from in self.inputs() {
            if let OutputPinRef::Operation { op, .. } = from
                && !operands.contains(&op)
            {
                operands.push(op);
            }
        }
        operands
    }

    /// See `Traits::callee_output`. A switcher and a state read output a
    /// call's only sometimes (a transition blends, a read of a written value
    /// calls nothing), so they publish theirs.
    pub(crate) fn is_callee_output(&self) -> bool {
        for_each_operation!(self, op => op.traits().callee_output)
    }

    /// See `Traits::sink`.
    pub(crate) fn is_sink(&self) -> bool {
        for_each_operation!(self, op => op.traits().sink)
    }

    /// See `Traits::placeholder_while_pending`.
    pub(crate) fn placeholder_while_pending(&self) -> Option<Placeholder> {
        for_each_operation!(self, op => (op.traits().placeholder_while_pending)(op))
    }

    /// See `Traits::warmable`.
    pub(crate) fn is_warmable(&self) -> bool {
        for_each_operation!(self, op => op.traits().warmable)
    }

    /// See `Traits::reads_files`.
    pub(crate) fn reads_files(&self) -> bool {
        for_each_operation!(self, op => op.traits().reads_files)
    }

    /// See `Traits::key_kind`.
    pub(crate) fn key_kind(&self) -> KeyKind {
        for_each_operation!(self, op => (op.traits().key_kind)(op))
    }

    /// See `Traits::audio_input_duration`.
    pub(crate) fn audio_input_duration(&self) -> Option<std::time::Duration> {
        for_each_operation!(self, op => (op.traits().audio_input_duration)(op))
    }
}

/// How an op runs (`Operation::runs_as`).
pub(crate) enum RunsAs<'a> {
    /// It computes its outputs as it runs.
    Inline(&'a dyn Execute),
    /// It hands its slow work to a job.
    Job(&'a dyn ExecuteJob),
}

/// What an op's call slots run (`Operation::call_slots`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallSlots {
    /// The op makes no call.
    None,
    /// One function per slot: a switcher's scenes then its transition, a
    /// call's callee, a state read's initial, a match's `some` then `none`.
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
