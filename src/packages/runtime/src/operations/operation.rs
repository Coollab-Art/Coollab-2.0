//! The generated, executable ops. `Operation` is the closed opcode set, one
//! variant per `Op*` struct, run through `Execute` or, for a job, through
//! `ExecuteJob`; each kind answers its `Traits` in its own file. Each variant
//! holds its inputs as typed `InputPin`s (the edge lives on the pin); `Source`s
//! and inter-operation edges are referenced via `Operand`. See
//! `85-IrGraph and OpList.md`.

use crate::UiNodePath;
use crate::graph::{
    CallPlan, Execute, ExecuteJob, ExternalLeaf, Key, KeyKind, Keying, OpTraits, PlanContext,
    PlanStateChange, Planned,
};
use crate::jobs::{JobSuccession, Placeholder};
use crate::operations::prelude::*;
use utils::{Result, internal_error};

/// The closed opcode set. What enters a function from elsewhere (constants,
/// parameters, stored values, the render size) is an `Operand`, not an op; subgraphs are inlined away by `codegen` (no variant), and a gated
/// body is a function an op calls. Each variant holds one `Op*` struct, run
/// through `Execute`.
#[derive(Debug, Clone, Hash, strum::IntoStaticStr, strum::EnumDiscriminants)]
#[strum(serialize_all = "title_case")]
// Its kind, for what is counted and profiled by kind: a typo in a test's
// `OperationKind::RenderPass` fails to compile, where one in "Render Pass"
// would count zero.
#[strum_discriminants(
    name(OperationKind),
    derive(
        Hash,
        PartialOrd,
        Ord,
        strum::IntoStaticStr,
        strum::EnumCount,
        strum::EnumIter
    ),
    strum(serialize_all = "title_case")
)]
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
    FlatImage(OpFlatImage),
    UninitializedDepth(OpUninitializedDepth),
    UninitializedImage(OpUninitializedImage),
    ZeroedBuffer(OpZeroedBuffer),
    GrowBuffer(OpGrowBuffer),
    UninitializedBuffer(OpUninitializedBuffer),
    LoadFile(OpLoadFile),
    EmbeddedFile(OpEmbeddedFile),
    DecodeImage(OpDecodeImage),
    VertexBuffer(OpVertexBuffer),
    IndexBuffer(OpIndexBuffer),
    UniformBuffer(OpUniformBuffer),
    ColorAttachment(OpColorAttachment),
    DepthStencilAttachment(OpDepthStencilAttachment),
    MathExpression(OpMathExpression),
    CompareNumbers(OpCompareNumbers),
    EventWhen(OpEventWhen),
    FloatToText(OpFloatToText),
    TextTemplate(OpTextTemplate),
    ParseFont(OpParseFont),
    DefaultFont(OpDefaultFont),
    ParseString(OpParseString),
    ParseCsv(OpParseCsv),
    ReadTable(OpReadTable),
    KeepFirstElements(OpKeepFirstElements),
    PackRows(OpPackRows),
    ElementCount(OpElementCount),
    EmptyBuffer(OpEmptyBuffer),
    PoolSnapshot(OpPoolSnapshot),
    PresizePool(OpPresizePool),
    GatherElements(OpGatherElements),
    SortByKeys(OpSortByKeys),
    SortOrder(OpSortOrder),
    ReadBack(OpReadBack),
    IndicesOfTrue(OpIndicesOfTrue),
    PairRows(OpPairRows),
    ForEachRow(OpForEachRow),
    PlainTextToRichText(OpPlainTextToRichText),
    MarkdownToRichText(OpMarkdownToRichText),
    AnimateTextFall(OpAnimateTextFall),
    AnimateTextRotate(OpAnimateTextRotate),
    AnimateTextScale(OpAnimateTextScale),
    ShapeText(OpShapeText),
    GenerateGlyphAtlas(OpGenerateGlyphAtlas),
    TextMesher(OpTextMesher),
    ResizeImage(OpResizeImage),
    ConvertImage(OpConvertImage),
    Mipmapped(OpMipmapped),
    JoinImageStorage(OpJoinImageStorage),
    ImageSize(OpImageSize),
    SetImageSpan(OpSetImageSpan),
    ReadImageSpan(OpReadImageSpan),
    ConversionFlags(OpConversionFlags),
    StoredInSpace(OpStoredInSpace),
    RegionCorners(OpRegionCorners),
    BakeRegion(OpBakeRegion),
    SplitImageSize(OpSplitImageSize),
    ImageSizeFromComponents(OpImageSizeFromComponents),
    ColumnsToImage(OpColumnsToImage),
    Convert(OpConvert),
    CountFromInteger(OpCountFromInteger),
    Switcher(OpSwitcher),
    OrbitCamera(OpOrbitCamera),
    LastSamples(OpLastSamples),
    Downsample(OpDownsample),
    #[strum(serialize = "FFT")]
    Fft(OpFft),
    AudioVolume(OpAudioVolume),
    Downmix(OpDownmix),
    Spectrum(OpSpectrum),
    BandAmplitude(OpBandAmplitude),
    SmoothedLevel(OpSmoothedLevel),
    SmoothedLevels(OpSmoothedLevels),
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
            Operation::FlatImage($op) => $body,
            Operation::UninitializedDepth($op) => $body,
            Operation::UninitializedImage($op) => $body,
            Operation::ZeroedBuffer($op) => $body,
            Operation::GrowBuffer($op) => $body,
            Operation::UninitializedBuffer($op) => $body,
            Operation::LoadFile($op) => $body,
            Operation::EmbeddedFile($op) => $body,
            Operation::DecodeImage($op) => $body,
            Operation::VertexBuffer($op) => $body,
            Operation::IndexBuffer($op) => $body,
            Operation::UniformBuffer($op) => $body,
            Operation::ColorAttachment($op) => $body,
            Operation::DepthStencilAttachment($op) => $body,
            Operation::MathExpression($op) => $body,
            Operation::CompareNumbers($op) => $body,
            Operation::EventWhen($op) => $body,
            Operation::FloatToText($op) => $body,
            Operation::TextTemplate($op) => $body,
            Operation::ParseFont($op) => $body,
            Operation::DefaultFont($op) => $body,
            Operation::ParseString($op) => $body,
            Operation::ParseCsv($op) => $body,
            Operation::ReadTable($op) => $body,
            Operation::KeepFirstElements($op) => $body,
            Operation::PackRows($op) => $body,
            Operation::ElementCount($op) => $body,
            Operation::EmptyBuffer($op) => $body,
            Operation::PoolSnapshot($op) => $body,
            Operation::PresizePool($op) => $body,
            Operation::GatherElements($op) => $body,
            Operation::SortByKeys($op) => $body,
            Operation::SortOrder($op) => $body,
            Operation::ReadBack($op) => $body,
            Operation::IndicesOfTrue($op) => $body,
            Operation::PairRows($op) => $body,
            Operation::ForEachRow($op) => $body,
            Operation::PlainTextToRichText($op) => $body,
            Operation::MarkdownToRichText($op) => $body,
            Operation::AnimateTextFall($op) => $body,
            Operation::AnimateTextRotate($op) => $body,
            Operation::AnimateTextScale($op) => $body,
            Operation::ShapeText($op) => $body,
            Operation::GenerateGlyphAtlas($op) => $body,
            Operation::TextMesher($op) => $body,
            Operation::ResizeImage($op) => $body,
            Operation::ConvertImage($op) => $body,
            Operation::Mipmapped($op) => $body,
            Operation::JoinImageStorage($op) => $body,
            Operation::ImageSize($op) => $body,
            Operation::SetImageSpan($op) => $body,
            Operation::ReadImageSpan($op) => $body,
            Operation::ConversionFlags($op) => $body,
            Operation::StoredInSpace($op) => $body,
            Operation::RegionCorners($op) => $body,
            Operation::BakeRegion($op) => $body,
            Operation::SplitImageSize($op) => $body,
            Operation::ImageSizeFromComponents($op) => $body,
            Operation::ColumnsToImage($op) => $body,
            Operation::Convert($op) => $body,
            Operation::CountFromInteger($op) => $body,
            Operation::Switcher($op) => $body,
            Operation::OrbitCamera($op) => $body,
            Operation::LastSamples($op) => $body,
            Operation::Downsample($op) => $body,
            Operation::Fft($op) => $body,
            Operation::AudioVolume($op) => $body,
            Operation::Downmix($op) => $body,
            Operation::Spectrum($op) => $body,
            Operation::BandAmplitude($op) => $body,
            Operation::SmoothedLevel($op) => $body,
            Operation::SmoothedLevels($op) => $body,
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
            Operation::ParseCsv(op) => RunsAs::Job(op),
            Operation::ReadTable(op) => RunsAs::Job(op),
            Operation::SortOrder(op) => match op.runs {
                SortRuns::InFrame => RunsAs::Inline(op),
                SortRuns::InBackground => RunsAs::Job(op),
            },
            Operation::ReadBack(op) => RunsAs::Job(op),
            Operation::VideoPlayer(op) => RunsAs::Job(op),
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
            Operation::FlatImage(op) => RunsAs::Inline(op),
            Operation::UninitializedDepth(op) => RunsAs::Inline(op),
            Operation::UninitializedImage(op) => RunsAs::Inline(op),
            Operation::ZeroedBuffer(op) => RunsAs::Inline(op),
            Operation::GrowBuffer(op) => RunsAs::Inline(op),
            Operation::UninitializedBuffer(op) => RunsAs::Inline(op),
            Operation::EmbeddedFile(op) => RunsAs::Inline(op),
            Operation::VertexBuffer(op) => RunsAs::Inline(op),
            Operation::IndexBuffer(op) => RunsAs::Inline(op),
            Operation::UniformBuffer(op) => RunsAs::Inline(op),
            Operation::ColorAttachment(op) => RunsAs::Inline(op),
            Operation::DepthStencilAttachment(op) => RunsAs::Inline(op),
            Operation::MathExpression(op) => RunsAs::Inline(op),
            Operation::CompareNumbers(op) => RunsAs::Inline(op),
            Operation::EventWhen(op) => RunsAs::Inline(op),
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
            Operation::ConvertImage(op) => RunsAs::Inline(op),
            Operation::Mipmapped(op) => RunsAs::Inline(op),
            Operation::JoinImageStorage(op) => RunsAs::Inline(op),
            Operation::ImageSize(op) => RunsAs::Inline(op),
            Operation::SetImageSpan(op) => RunsAs::Inline(op),
            Operation::ReadImageSpan(op) => RunsAs::Inline(op),
            Operation::ConversionFlags(op) => RunsAs::Inline(op),
            Operation::StoredInSpace(op) => RunsAs::Inline(op),
            Operation::RegionCorners(op) => RunsAs::Inline(op),
            Operation::BakeRegion(op) => RunsAs::Inline(op),
            Operation::SplitImageSize(op) => RunsAs::Inline(op),
            Operation::ImageSizeFromComponents(op) => RunsAs::Inline(op),
            Operation::ColumnsToImage(op) => RunsAs::Inline(op),
            Operation::KeepFirstElements(op) => RunsAs::Inline(op),
            Operation::PackRows(op) => RunsAs::Inline(op),
            Operation::ElementCount(op) => RunsAs::Inline(op),
            Operation::EmptyBuffer(op) => RunsAs::Inline(op),
            Operation::PoolSnapshot(op) => RunsAs::Inline(op),
            Operation::PresizePool(op) => RunsAs::Inline(op),
            Operation::GatherElements(op) => RunsAs::Inline(op),
            Operation::SortByKeys(op) => RunsAs::Inline(op),
            Operation::IndicesOfTrue(op) => RunsAs::Inline(op),
            Operation::PairRows(op) => RunsAs::Inline(op),
            Operation::ForEachRow(op) => RunsAs::Inline(op),
            Operation::Convert(op) => RunsAs::Inline(op),
            Operation::CountFromInteger(op) => RunsAs::Inline(op),
            Operation::Switcher(op) => RunsAs::Inline(op),
            Operation::OrbitCamera(op) => RunsAs::Inline(op),
            Operation::LastSamples(op) => RunsAs::Inline(op),
            Operation::Downsample(op) => RunsAs::Inline(op),
            Operation::Fft(op) => RunsAs::Inline(op),
            Operation::AudioVolume(op) => RunsAs::Inline(op),
            Operation::Downmix(op) => RunsAs::Inline(op),
            Operation::Spectrum(op) => RunsAs::Inline(op),
            Operation::BandAmplitude(op) => RunsAs::Inline(op),
            Operation::SmoothedLevel(op) => RunsAs::Inline(op),
            Operation::SmoothedLevels(op) => RunsAs::Inline(op),
            Operation::Call(op) => RunsAs::Inline(op),
            Operation::MatchOption(op) => RunsAs::Inline(op),
            Operation::DefaultFont(op) => RunsAs::Inline(op),
        }
    }

    /// Whether the op's work is slow, and so a job (`ExecuteJob`).
    pub(crate) fn is_job(&self) -> bool {
        matches!(self.runs_as(), RunsAs::Job(_))
    }

    /// How its jobs follow each other; `None` when it is no job.
    pub(crate) fn succession(&self) -> Option<JobSuccession> {
        match self.runs_as() {
            RunsAs::Job(job_op) => Some(job_op.succession()),
            RunsAs::Inline(_) => None,
        }
    }

    /// See `Traits::unsupported`.
    pub fn verify_supported(&self) -> Result<()> {
        for_each_operation!(self, op => (op.traits().unsupported)()).map_or(Ok(()), Err)
    }

    /// Its call site, if a UiNode placed it: a call's, or a UiNode's applied
    /// to every row (`OpCall::call_site`).
    pub fn call_site(&self) -> Option<&UiNodePath> {
        match self {
            Operation::Call(op) => op.call_site.as_ref(),
            Operation::ForEachRow(op) => op.call_site.as_ref(),
            Operation::Switcher(op) => op.call_site.as_ref(),
            _ => None,
        }
    }

    /// Whether running it records GPU work, which a body called once per row
    /// may not do yet (`OpForEachRow`): a call's or a switcher's callees
    /// answer for themselves.
    pub fn records_gpu_work(&self) -> bool {
        match self {
            Operation::RenderPass(_)
            | Operation::ComputePass(_)
            | Operation::ReadBack(_)
            | Operation::ShaderModule(_)
            | Operation::BindGroupLayout(_)
            | Operation::Sampler(_)
            | Operation::RenderPipeline(_)
            | Operation::ComputePipeline(_)
            | Operation::FlatColorImage(_)
            | Operation::FlatImage(_)
            | Operation::UninitializedDepth(_)
            | Operation::UninitializedImage(_)
            | Operation::ZeroedBuffer(_)
            | Operation::GrowBuffer(_)
            | Operation::UninitializedBuffer(_)
            | Operation::DecodeImage(_)
            | Operation::VertexBuffer(_)
            | Operation::IndexBuffer(_)
            | Operation::UniformBuffer(_)
            | Operation::ColorAttachment(_)
            | Operation::DepthStencilAttachment(_)
            | Operation::GenerateGlyphAtlas(_)
            | Operation::TextMesher(_)
            | Operation::ResizeImage(_)
            | Operation::ConvertImage(_)
            | Operation::Mipmapped(_)
            | Operation::ColumnsToImage(_)
            | Operation::SortByKeys(_)
            | Operation::VideoPlayer(_) => true,
            Operation::StateRead(_)
            | Operation::StateWrite(_)
            | Operation::LoadFile(_)
            | Operation::EmbeddedFile(_)
            | Operation::MathExpression(_)
            | Operation::CompareNumbers(_)
            | Operation::EventWhen(_)
            | Operation::FloatToText(_)
            | Operation::TextTemplate(_)
            | Operation::ParseFont(_)
            | Operation::DefaultFont(_)
            | Operation::ParseString(_)
            | Operation::ParseCsv(_)
            | Operation::ReadTable(_)
            | Operation::KeepFirstElements(_)
            | Operation::PackRows(_)
            | Operation::ElementCount(_)
            | Operation::EmptyBuffer(_)
            | Operation::PoolSnapshot(_)
            | Operation::PresizePool(_)
            // A buffer made on the GPU is gathered there, but only an op
            // recording GPU work makes one, which a body called per row
            // cannot hold.
            | Operation::GatherElements(_)
            | Operation::SortOrder(_)
            | Operation::IndicesOfTrue(_)
            | Operation::PairRows(_)
            | Operation::ForEachRow(_)
            | Operation::PlainTextToRichText(_)
            | Operation::MarkdownToRichText(_)
            | Operation::AnimateTextFall(_)
            | Operation::AnimateTextRotate(_)
            | Operation::AnimateTextScale(_)
            | Operation::ShapeText(_)
            | Operation::ImageSize(_)
            | Operation::SetImageSpan(_)
            | Operation::ReadImageSpan(_)
            | Operation::ConversionFlags(_)
            | Operation::StoredInSpace(_)
            | Operation::RegionCorners(_)
            | Operation::BakeRegion(_)
            | Operation::JoinImageStorage(_)
            | Operation::SplitImageSize(_)
            | Operation::ImageSizeFromComponents(_)
            | Operation::Convert(_)
            | Operation::CountFromInteger(_)
            | Operation::Switcher(_)
            | Operation::OrbitCamera(_)
            | Operation::LastSamples(_)
            | Operation::Downsample(_)
            | Operation::Fft(_)
            | Operation::AudioVolume(_)
            | Operation::Downmix(_)
            | Operation::Spectrum(_)
            | Operation::BandAmplitude(_)
            | Operation::SmoothedLevel(_)
            | Operation::SmoothedLevels(_)
            | Operation::Call(_)
            | Operation::MatchOption(_) => false,
        }
    }

    /// See `Planner::callees`: none for an op making no call.
    pub fn callees(&self, function: &DataFunctionCode) -> Result<Callees> {
        for_each_operation!(self, op => match op.traits().keying {
            Keying::Plan(planner) => (planner.callees)(op, function),
            Keying::Kind(_) => Ok(Callees::None),
        })
    }

    /// Whether it makes calls, which its plan decides (`Keying::Plan`).
    pub(crate) fn makes_calls(&self) -> bool {
        for_each_operation!(self, op => matches!(op.traits().keying, Keying::Plan(_)))
    }

    /// See `Planner::state_change`: nothing for an op making no call.
    pub(crate) fn plan_state_change(&self) -> PlanStateChange {
        for_each_operation!(self, op => match op.traits().keying {
            Keying::Plan(planner) => (planner.state_change)(op),
            Keying::Kind(_) => PlanStateChange::Nothing,
        })
    }

    /// How its key is made, for an op making no call; `None` for one making
    /// calls, keyed by its plan.
    pub(crate) fn key_kind(&self) -> Option<KeyKind> {
        for_each_operation!(self, op => match op.traits().keying {
            Keying::Kind(kind) => Some(kind(op)),
            Keying::Plan(_) => None,
        })
    }

    /// What its key reads beyond its inputs that changes from outside the
    /// function: its `KeyKind`'s, or the state its plan reads.
    pub(crate) fn external_leaf(&self) -> Option<ExternalLeaf> {
        for_each_operation!(self, op => match op.traits().keying {
            Keying::Kind(kind) => kind(op).external_leaf(),
            Keying::Plan(planner) => planner.reads_state.then_some(ExternalLeaf::State),
        })
    }

    /// See `Planner::argument_pins`, then the role pins it forwards; none
    /// for an op making no call.
    pub(crate) fn argument_pins(&self) -> Vec<Operand> {
        for_each_operation!(self, op => match op.traits().keying {
            Keying::Plan(planner) => {
                let mut pins = (planner.argument_pins)(op);
                if let Some(roles) = (planner.forwarded_roles)(op) {
                    pins.extend(roles.argument_pins());
                }
                pins
            }
            Keying::Kind(_) => Vec::new(),
        })
    }

    /// The input pins whose data its plan reads: all but the argument pins
    /// its planner passes - a role pin it forwards may be read by its plan
    /// too (the switcher's current time). None for an op making no call.
    pub(crate) fn plan_inputs(&self) -> Vec<Operand> {
        let argument_pins = for_each_operation!(self, op => match op.traits().keying {
            Keying::Plan(planner) => (planner.argument_pins)(op),
            Keying::Kind(_) => return Vec::new(),
        });
        // One occurrence per argument pin: an operand both an argument and a
        // plan input (a fixed-rate call's current time) stays a plan input.
        let mut inputs = self.inputs();
        for pin in argument_pins {
            if let Some(index) = inputs.iter().position(|from| *from == pin) {
                inputs.remove(index);
            }
        }
        inputs
    }

    /// The calls it makes this pull (`Planner::plan`), each - the steps of
    /// its callee too - passed the role pins it forwards to that body after
    /// what the plan gives.
    pub(crate) fn plan(&self, ctx: &mut PlanContext<'_>) -> Result<CallPlan> {
        for_each_operation!(self, op => match op.traits().keying {
            Keying::Plan(planner) => {
                let mut plan = (planner.plan)(op, ctx)?;
                if let Some(roles) = (planner.forwarded_roles)(op)
                    && !roles.inputs.is_empty()
                    && let Planned::Calls { calls, .. } = &mut plan.planned
                {
                    // After the planner's own, as `argument_pins` lists them.
                    let planner_pin_count = (planner.argument_pins)(op).len();
                    let callees = (planner.callees)(op, &ctx.function.code)?;
                    for call in calls.iter_mut().chain(&mut plan.callee_steps) {
                        let body = call.callee.body(&callees)?;
                        call.arguments
                            .extend(roles.arguments_of(body, planner_pin_count)?);
                    }
                }
                Ok(plan)
            }
            Keying::Kind(_) => Err(internal_error!("an op making no call was planned")),
        })
    }

    /// The key of the op's configuration (`InputPins::configuration_key`),
    /// its kind included: two kinds of op with alike fields key apart.
    pub(crate) fn kind_and_configuration_key(&self) -> Key {
        let own = for_each_operation!(self, op => op.configuration_key());
        Key::of(&(std::mem::discriminant(self), own))
    }

    /// Every input pin's producer, in field order (`InputPins`, derived). The
    /// single source of truth for an op's inputs - drives both keying
    /// (`graph/keying.rs`) and the executor's reachability (via
    /// `input_operations`). `Source` references included; the op resolves
    /// each by `Operand`. See
    /// `98-Pure Operations and Derived Versioning.md`.
    pub fn inputs(&self) -> Vec<Operand> {
        for_each_operation!(self, op => op.inputs())
    }

    /// Distinct upstream operations this op reads. Drives the executor's
    /// reachability walk. `Source` references are not operations. Order is
    /// irrelevant - ops resolve pins by `Operand`.
    pub fn input_operations(&self) -> Vec<OpIndex> {
        let mut operands = Vec::new();
        for from in self.inputs() {
            if let Some(op) = from.op()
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

    /// See `Traits::makes_device_objects`.
    pub(crate) fn makes_device_objects(&self) -> bool {
        for_each_operation!(self, op => op.traits().makes_device_objects)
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
}

/// How an op runs (`Operation::runs_as`).
pub(crate) enum RunsAs<'a> {
    /// It computes its outputs as it runs.
    Inline(&'a dyn Execute),
    /// It hands its slow work to a job.
    Job(&'a dyn ExecuteJob),
}

/// What an op's calls run (`Operation::callees`), by [`CallIndex`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Callees {
    /// The op makes no call.
    None,
    /// One function per callee: a call's callee, a state read's seed, a match's `some` then
    /// `none`.
    Fixed(Vec<DataFunctionId>),
    /// The same function for every call, made a number of times only known
    /// when running: a row's (`OpForEachRow`), a row count being data.
    Repeated(DataFunctionId),
    /// Functions by position, then functions each called under a key of its own
    /// (`CallIndex::Keyed`), so a call's state follows its callee as the others come and go: a
    /// switcher's transition and transparent fill, then its clips.
    Keyed {
        fixed: Vec<DataFunctionId>,
        keyed: Vec<(Key, DataFunctionId)>,
    },
}

/// Which of an op's calls one is: what its call path, and so its state, is
/// kept under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallIndex {
    /// The callee at this index of `Callees::Fixed`, or of `Callees::Keyed`'s `fixed`.
    Fixed(usize),
    /// One call of `Callees::Repeated`'s body, or the callee of this key of `Callees::Keyed`, by
    /// what tells it from the others (a row's element id, else its index; a clip's placement):
    /// its state follows it wherever it falls among them.
    Keyed(Key),
}

impl CallIndex {
    /// Which of its op's bodies it runs, its op making the calls of `callees`, for an op whose
    /// roles are forwarded for it (`Planner::forwarded_roles`): a fixed callee its own, every
    /// call of a repeated body that body. A keyed callee (`Callees::Keyed`) has none: its op
    /// forwards its roles itself.
    pub fn body(self, callees: &Callees) -> Result<usize> {
        match (self, callees) {
            (CallIndex::Fixed(callee), _) => Ok(callee),
            (CallIndex::Keyed(_), Callees::Repeated(_)) => Ok(0),
            (CallIndex::Keyed(key), Callees::None | Callees::Fixed(_) | Callees::Keyed { .. }) => {
                Err(internal_error!(
                    "the keyed call {key:?} has no body its roles are forwarded to"
                ))
            }
        }
    }
}

impl Callees {
    /// `None` for a call the op never makes.
    pub fn function_at(&self, call: CallIndex) -> Option<DataFunctionId> {
        match (self, call) {
            (Callees::Fixed(functions), CallIndex::Fixed(callee)) => functions.get(callee).copied(),
            (Callees::Repeated(function), CallIndex::Keyed(_)) => Some(*function),
            (Callees::Keyed { fixed, .. }, CallIndex::Fixed(callee)) => fixed.get(callee).copied(),
            (Callees::Keyed { keyed, .. }, CallIndex::Keyed(key)) => (keyed.iter())
                .find(|(callee, _)| *callee == key)
                .map(|(_, function)| *function),
            (Callees::None, _)
            | (Callees::Fixed(_), CallIndex::Keyed(_))
            | (Callees::Repeated(_), CallIndex::Fixed(_)) => None,
        }
    }

    /// Every function a callee runs.
    pub fn into_functions(self) -> Vec<DataFunctionId> {
        match self {
            Callees::None => Vec::new(),
            Callees::Fixed(functions) => functions,
            Callees::Repeated(function) => vec![function],
            Callees::Keyed { fixed, keyed } => (fixed.into_iter())
                .chain(keyed.into_iter().map(|(_, function)| function))
                .collect(),
        }
    }
}
