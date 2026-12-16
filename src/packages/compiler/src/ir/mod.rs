//! The intermediate graph (`IrGraph`): one compilation unit's flat
//! `Vec<IrNode>`, operations and sources alike, with no distinction between
//! them (that is `codegen`'s job). It is **terminal**: produced by expansion,
//! consumed by codegen, never nested in another graph and never expanded again -
//! the nestable, editable form is `hir_graph::HirGraph`.
//!
//! An `IrNode` is one of the `ir_nodes` atomics, erased into this enum; nothing
//! else reaches an `IrGraph`, which is why the composites (`gpu_helpers`,
//! `image`, `renderer_3d` and `text`) live outside this module. An `IrGraph`'s
//! `HirParameterDyn`s are its `DataFunction`'s **parameters**, read through
//! `Operand::Parameter`, which the container supplies per call.
//!
//! See `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`,
//! `105-Graph as Node and Ir Wrapper.md` (the graph-as-HirNode model; its `Ir`
//! wrapper is gone - a unit's stored values are declared by the
//! stored reads that read them (`HirGraph::stored_read`), and land on its `DataFunction`),
//! `108-Pin-Model Overhaul.md`, and `125-Multi-Output Operations.md`.

mod codegen;
mod ir_nodes;
mod mip_chains;
mod ubo_layout;
// Not exported: a graph reaches codegen only through `compile_unit`, past
// the passes it runs first.
pub(crate) use codegen::codegen;
pub(crate) use codegen::{
    Codegen, ForwardsRoles, GeneratedNode, Lower, LowersTo, PassesRoles, pass_role_through_pins,
    role_pin_index, roles_read,
};
// With the runtime prelude glob-imported below, a name defined on both sides is
// ambiguous and silently unreachable as `crate::ir::X`: a support type mirrored
// on both sides needs a different name on each.
/// With the HirNodes `compiler::ir::*` brings, what reaches their pins (`input_pin`).
pub use crate::pin::InputPinGroup;
pub use ir_nodes::*;
pub(crate) use mip_chains::place_mip_chains;
pub use ubo_layout::*;

use crate::hir_graph::{AddressedOutputs, HirNode, TypedHirNode};
use crate::pin::{
    InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress, OutputPinSpec, OutputPins,
    PinType, TypedAtConstruction,
};
use crate::role_input;
use crate::{BakeDecision, BakeDecisions, Callee, CompileDebugOptions, RecordedBake};
use runtime::operations::prelude::*;
use runtime::{AuthoredId, UiNodePath};
use slots::{AcceptedEncodings, InheritedRole, Role};
use std::collections::HashMap;
use utils::{OptionExt, Result};

/// Every atomic in the editable IR - operations and sources alike, with no
/// distinction between them (that is `codegen`'s job: operations become ordered
/// `Operation`s, sources become the resolved-on-reference pool).
#[derive(Debug, Clone, strum::IntoStaticStr)]
pub enum IrNode {
    // Operations.
    RenderPass(Box<HirRenderPass>),
    // Boxed: same reason as `RenderPass` - it carries several fat IR pin vectors.
    ComputePass(Box<HirComputePass>),
    StateRead(HirStateReadDyn),
    StateWrite(HirStateWriteDyn),
    // Boxed: the inline shader source / fat IR pins make them much larger than
    // the other variants.
    ShaderModule(Box<HirShaderModule>),
    BindGroupLayout(HirBindGroupLayout),
    // Boxed: 4 fat IR pins make it much larger than the other variants.
    Sampler(Box<HirSampler>),
    RenderPipeline(Box<HirRenderPipeline>),
    ComputePipeline(Box<HirComputePipeline>),
    FlatColorImage(HirFlatColorImage),
    FlatImage(HirFlatImage),
    UninitializedDepth(HirUninitializedDepth),
    UninitializedImage(HirUninitializedImage),
    ZeroedBuffer(HirZeroedBuffer),
    GrowBuffer(HirGrowBuffer),
    UninitializedBuffer(HirUninitializedBuffer),
    ColorAttachment(HirColorAttachment),
    DepthStencilAttachment(HirDepthStencilAttachment),
    LoadFile(HirLoadFile),
    EmbeddedFile(HirEmbeddedFile),
    DecodeImage(HirDecodeImage),
    VertexBuffer(HirVertexBuffer),
    IndexBuffer(HirIndexBuffer),
    UniformBuffer(HirUniformBuffer),
    MathExpression(HirMathExpression),
    CompareNumbers(HirCompareNumbers),
    EventWhen(HirEventWhen),
    FloatToText(HirFloatToText),
    TextTemplate(HirTextTemplate),
    ParseFont(HirParseFont),
    DefaultFont(HirDefaultFont),
    ParseString(HirParseString),
    // Boxed: it holds the Table it outputs, any number of columns.
    ParseCsv(Box<HirParseCsv>),
    // Boxed: it holds the Table it outputs, any number of columns.
    ReadTable(Box<HirReadTable>),
    KeepFirstElements(HirKeepFirstElements),
    PackRows(HirPackRows),
    ElementCount(HirElementCount),
    EmptyBuffer(HirEmptyBuffer),
    PoolSnapshot(Box<HirPoolSnapshot>),
    PresizePool(Box<HirPresizePool>),
    ReadBack(HirReadBack),
    GatherElements(HirGatherElements),
    SortByKeys(HirSortByKeys),
    // Boxed: it holds the Table it sorts, any number of columns.
    SortOrder(Box<HirSortOrder>),
    IndicesOfTrue(HirIndicesOfTrue),
    // Boxed: it holds the Tables it pairs, any number of them.
    PairRows(Box<HirPairRows>),
    // Boxed: its pins are a scene's, any number of them, and it holds the
    // Table it outputs.
    ForEachRow(Box<HirForEachRow>),
    // Boxed: 5+ fat IR pins make them much larger than the other variants.
    PlainTextToRichText(Box<HirPlainTextToRichText>),
    MarkdownToRichText(Box<HirMarkdownToRichText>),
    AnimateTextFall(Box<HirAnimateTextFall>),
    AnimateTextRotate(Box<HirAnimateTextRotate>),
    AnimateTextScale(Box<HirAnimateTextScale>),
    ShapeText(Box<HirShapeText>),
    GenerateGlyphAtlas(Box<HirGenerateGlyphAtlas>),
    TextMesher(Box<HirTextMesher>),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    ResizeImage(Box<HirResizeImage>),
    ConvertImage(Box<HirConvertImage>),
    Mipmapped(Box<HirMipmapped>),
    JoinImageStorage(HirJoinImageStorage),
    ImageSize(HirImageSize),
    // Boxed: its pin's storage requirement.
    Stored(Box<HirStored>),
    SetImageSpan(Box<HirSetImageSpan>),
    ReadImageSpan(HirReadImageSpan),
    ConversionFlags(HirConversionFlags),
    StoredInSpace(HirStoredInSpace),
    RegionCorners(HirRegionCorners),
    BakeRegion(HirBakeRegion),
    SplitImageSize(HirSplitImageSize),
    ImageSizeFromComponents(HirImageSizeFromComponents),
    ColumnsToImage(HirColumnsToImage),
    Convert(HirConvertDyn),
    CountFromInteger(HirCountFromInteger),
    // Boxed: the pins plus the held scenes and transition make it the largest
    // variant by far.
    Switcher(Box<HirSwitcher>),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    OrbitCamera(Box<HirOrbitCamera>),
    LastSamples(HirLastSamples),
    Downsample(HirDownsample),
    Fft(HirFft),
    AudioVolume(HirAudioVolume),
    DownmixColumns(HirDownmixColumns),
    Spectrum(HirSpectrum),
    BandAmplitude(HirBandAmplitude),
    SmoothedLevel(HirSmoothedLevel),
    SmoothedLevels(HirSmoothedLevels),
    // Boxed: a call's pins are a scene's, any number of them.
    Call(Box<HirCall>),
    // Boxed: it holds its two bodies.
    MatchOption(Box<HirMatchOption>),
    // Boxed: a Bundle's members are any number of pins.
    Bundle(Box<HirBundle>),
    // Boxed: its pin's type is the whole Bundle it reads a member of.
    BundleMember(Box<HirBundleMember>),
    // Boxed: its code and any number of input pins.
    ValueFunction(Box<HirValueFunction>),
    // Boxed: its code.
    CapturedFunction(Box<HirCapturedFunction>),
    VideoPlayer(Box<HirVideoPlayer>),
    // What enters the function from elsewhere, lowered to an `Operand`. The
    // varying-data-type ones pair a typed `Hir*<T>` builder with a
    // `Hir*Dyn` form that is both the erased payload stored here *and* a HirNode
    // you can `add_node` when the data type is only known at runtime.
    // See `139-Dynamically-Typed Source Nodes.md`.
    Constant(HirConstantDyn),
    StoredRead(HirStoredReadDyn),
    Parameter(HirParameterDyn),
}

/// Run `$body` against the inner concrete HirNode of any `IrNode` variant.
macro_rules! with_node {
    ($self:expr, $node:ident => $body:expr) => {
        match $self {
            IrNode::RenderPass($node) => $body,
            IrNode::ComputePass($node) => $body,
            IrNode::StateRead($node) => $body,
            IrNode::StateWrite($node) => $body,
            IrNode::ShaderModule($node) => $body,
            IrNode::BindGroupLayout($node) => $body,
            IrNode::Sampler($node) => $body,
            IrNode::RenderPipeline($node) => $body,
            IrNode::ComputePipeline($node) => $body,
            IrNode::FlatColorImage($node) => $body,
            IrNode::FlatImage($node) => $body,
            IrNode::UninitializedDepth($node) => $body,
            IrNode::UninitializedImage($node) => $body,
            IrNode::ZeroedBuffer($node) => $body,
            IrNode::GrowBuffer($node) => $body,
            IrNode::UninitializedBuffer($node) => $body,
            IrNode::ColorAttachment($node) => $body,
            IrNode::DepthStencilAttachment($node) => $body,
            IrNode::LoadFile($node) => $body,
            IrNode::EmbeddedFile($node) => $body,
            IrNode::DecodeImage($node) => $body,
            IrNode::VertexBuffer($node) => $body,
            IrNode::IndexBuffer($node) => $body,
            IrNode::UniformBuffer($node) => $body,
            IrNode::MathExpression($node) => $body,
            IrNode::CompareNumbers($node) => $body,
            IrNode::EventWhen($node) => $body,
            IrNode::FloatToText($node) => $body,
            IrNode::TextTemplate($node) => $body,
            IrNode::ParseFont($node) => $body,
            IrNode::DefaultFont($node) => $body,
            IrNode::ParseString($node) => $body,
            IrNode::ParseCsv($node) => $body,
            IrNode::ReadTable($node) => $body,
            IrNode::KeepFirstElements($node) => $body,
            IrNode::PackRows($node) => $body,
            IrNode::ElementCount($node) => $body,
            IrNode::EmptyBuffer($node) => $body,
            IrNode::PoolSnapshot($node) => $body,
            IrNode::PresizePool($node) => $body,
            IrNode::ReadBack($node) => $body,
            IrNode::GatherElements($node) => $body,
            IrNode::SortByKeys($node) => $body,
            IrNode::SortOrder($node) => $body,
            IrNode::IndicesOfTrue($node) => $body,
            IrNode::PairRows($node) => $body,
            IrNode::ForEachRow($node) => $body,
            IrNode::PlainTextToRichText($node) => $body,
            IrNode::MarkdownToRichText($node) => $body,
            IrNode::AnimateTextFall($node) => $body,
            IrNode::AnimateTextRotate($node) => $body,
            IrNode::AnimateTextScale($node) => $body,
            IrNode::ShapeText($node) => $body,
            IrNode::GenerateGlyphAtlas($node) => $body,
            IrNode::TextMesher($node) => $body,
            IrNode::ResizeImage($node) => $body,
            IrNode::ConvertImage($node) => $body,
            IrNode::Mipmapped($node) => $body,
            IrNode::JoinImageStorage($node) => $body,
            IrNode::ImageSize($node) => $body,
            IrNode::Stored($node) => $body,
            IrNode::SetImageSpan($node) => $body,
            IrNode::ReadImageSpan($node) => $body,
            IrNode::ConversionFlags($node) => $body,
            IrNode::StoredInSpace($node) => $body,
            IrNode::RegionCorners($node) => $body,
            IrNode::BakeRegion($node) => $body,
            IrNode::SplitImageSize($node) => $body,
            IrNode::ImageSizeFromComponents($node) => $body,
            IrNode::ColumnsToImage($node) => $body,
            IrNode::Convert($node) => $body,
            IrNode::CountFromInteger($node) => $body,
            IrNode::Switcher($node) => $body,
            IrNode::OrbitCamera($node) => $body,
            IrNode::LastSamples($node) => $body,
            IrNode::Downsample($node) => $body,
            IrNode::Fft($node) => $body,
            IrNode::AudioVolume($node) => $body,
            IrNode::DownmixColumns($node) => $body,
            IrNode::Spectrum($node) => $body,
            IrNode::BandAmplitude($node) => $body,
            IrNode::SmoothedLevel($node) => $body,
            IrNode::SmoothedLevels($node) => $body,
            IrNode::Call($node) => $body,
            IrNode::MatchOption($node) => $body,
            IrNode::Bundle($node) => $body,
            IrNode::BundleMember($node) => $body,
            IrNode::ValueFunction($node) => $body,
            IrNode::CapturedFunction($node) => $body,
            IrNode::VideoPlayer($node) => $body,
            IrNode::Constant($node) => $body,
            IrNode::StoredRead($node) => $body,
            IrNode::Parameter($node) => $body,
        }
    };
}

impl IrNode {
    /// The UiNode that placed it, what its errors attach to: a call's site,
    /// none for any other IrNode.
    pub(crate) fn placed_by(&self) -> Option<AuthoredId> {
        match self {
            IrNode::Call(call) => call.call_site.as_ref().map(UiNodePath::outermost),
            _ => None,
        }
    }

    pub(crate) fn lowers_to(&self) -> LowersTo {
        with_node!(self, node => node.lowers_to())
    }

    pub(crate) fn lower(&self, codegen: &mut Codegen<'_>) -> utils::Result<GeneratedNode> {
        with_node!(self, node => node.lower(codegen))
    }
}

impl InputPinGroup for IrNode {
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        with_node!(self, node => node.input_pins())
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        with_node!(self, node => node.input_pins_mut())
    }
}

impl IrNode {
    /// How an error names it: its label, quoted, else its kind.
    pub(crate) fn display_name(&self) -> String {
        match self.label() {
            Some(label) => format!("'{label}'"),
            None => <&'static str>::from(self).to_owned(),
        }
    }
}

impl HirNode for IrNode {
    fn label(&self) -> Option<&str> {
        with_node!(self, node => node.label())
    }
    fn set_label(&mut self, label: String) {
        with_node!(self, node => node.set_label(label))
    }
    fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        with_node!(self, node => node.output_pin_specs())
    }
    fn callees(&self) -> Vec<Callee> {
        with_node!(self, node => node.callees())
    }
}

/// The spec of the output `from` names among `nodes`.
pub(crate) fn output_spec(nodes: &[IrNode], from: OutputPinAddress) -> Result<OutputPinSpec> {
    nodes
        .get(from.node.0)
        .with_internal_context(|| format!("no node at {:?}", from.node))?
        .output_pin_specs()
        .into_iter()
        .nth(from.output)
        .with_internal_context(|| format!("no output {} at {:?}", from.output, from.node))
}

/// Erasure into the `IrNode` enum - how an *atomic* HirNode reaches the graph's
/// `Vec<IrNode>`. Generated by `impl_ir_node!`; a composite has none (it has no
/// single variant to be).
pub trait IntoIrNode {
    fn into_node(self) -> IrNode;
}

/// For an atomic HirNode: implements `IntoIrNode` (its `IrNode` enum variant),
/// `TypedHirNode` (the typed `add_node` handle) *and* the HirNode's
/// `output_pin_specs` descriptors, all from one output declaration - so the data
/// types are declared once, in the HirNode's own file. `boxed` wraps the enum
/// payload in a `Box`. Invoke it next to the struct, iff the type is an atomic
/// HirNode: that invocation *is* the atomic/composite distinction.
///
/// Two forms, by output shape:
/// - single output, from its pin type:
///   `impl_ir_node!(HirImageSize => DtyImageSize, ImageSize);`
/// - several outputs, all statically typed and always present, from a
///   `#[derive(StaticOutputs)]` struct:
///   `impl_ir_node!(boxed HirOrbitCamera => outputs OrbitCameraOutputs, OrbitCamera);`
///
/// A single output may add the encoding it produces, from a method of the
/// HirNode returning a `slots::ProducedEncoding` and the format it fixes, if
/// any, which the conversion pass reads
/// along the wires (`encodings::produced_encoding`):
/// `impl_ir_node!(HirFlatColorImage => DtyColorImage, FlatColorImage, produces Self::produces);`
///
/// A single output typed when the HirNode is built - an image of its input's
/// ValueType, of its encoding's - is `typed`, its type the HirNode's
/// `DataOutputNode::data_type`:
/// `impl_ir_node!(HirFlatImage => typed, FlatImage, produces Self::produces);`
///
/// The pin type must carry `WithDataType`, so no output is an image of no
/// ValueType (`DtyAnyImage`). A HirNode whose output *set* varies with its config
/// (`HirRenderPass`) hand-writes these instead. See `108-Pin-Model Overhaul.md`.
macro_rules! impl_ir_node {
    ($ty:ident => typed, $variant:ident, produces $produces:path) => {
        impl_ir_node!(@typed $ty, self => $crate::ir::IrNode::$variant(self), $produces);
    };
    (boxed $ty:ident => typed, $variant:ident, produces $produces:path) => {
        impl_ir_node!(@typed $ty, self => $crate::ir::IrNode::$variant(Box::new(self)), $produces);
    };
    ($ty:ident => typed, $variant:ident) => {
        impl_ir_node!(@typed $ty, self => $crate::ir::IrNode::$variant(self));
    };
    (@typed $ty:ident, $self:ident => $into:expr $(, $produces:path)?) => {
        impl $crate::ir::IntoIrNode for $ty {
            fn into_node($self) -> $crate::ir::IrNode {
                $into
            }
        }
        impl $crate::hir_graph::TypedHirNode for $ty {
            type Outputs = $crate::pin::OutputPin<$crate::pin::TypedAtConstruction>;
            fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                graph.add_atomic(self)
            }
        }
        impl $ty {
            /// The HirNode's single output pin descriptor (feeds `HirNode::output_pin_specs`).
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::pin::OutputPinSpec> {
                let spec = $crate::pin::OutputPinSpec::new(
                    "output",
                    $crate::hir_graph::DataOutputNode::data_type(self),
                );
                $(
                    let spec = spec.producing($produces(self));
                )?
                vec![spec]
            }
        }
    };
    ($ty:ident => outputs $outputs:ty, $variant:ident) => {
        impl_ir_node!(@multi $ty => $outputs, $variant, self => $crate::ir::IrNode::$variant(self));
    };
    (boxed $ty:ident => outputs $outputs:ty, $variant:ident) => {
        impl_ir_node!(@multi $ty => $outputs, $variant, self => $crate::ir::IrNode::$variant(Box::new(self)));
    };
    (@multi $ty:ident => $outputs:ty, $variant:ident, $self:ident => $into:expr) => {
        impl $crate::ir::IntoIrNode for $ty {
            fn into_node($self) -> $crate::ir::IrNode {
                $into
            }
        }
        impl $crate::hir_graph::TypedHirNode for $ty {
            type Outputs = $outputs;
            fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                graph.add_atomic(self)
            }
        }
        impl $ty {
            /// The HirNode's output pin descriptors, straight off its `Outputs`
            /// struct (feeds `HirNode::output_pin_specs`) - so the descriptors
            /// and the typed handle cannot disagree.
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::pin::OutputPinSpec> {
                <$outputs as $crate::hir_graph::StaticOutputs>::descriptors()
            }
        }
    };
    ($ty:ident => $pin:ty, $variant:ident, produces $produces:path) => {
        impl_ir_node!(@single $ty => $pin, $variant, self => $crate::ir::IrNode::$variant(self), $produces);
    };
    (boxed $ty:ident => $pin:ty, $variant:ident, produces $produces:path) => {
        impl_ir_node!(@single $ty => $pin, $variant, self => $crate::ir::IrNode::$variant(Box::new(self)), $produces);
    };
    ($ty:ident => $pin:ty, $variant:ident) => {
        impl_ir_node!(@single $ty => $pin, $variant, self => $crate::ir::IrNode::$variant(self));
    };
    (boxed $ty:ident => $pin:ty, $variant:ident) => {
        impl_ir_node!(@single $ty => $pin, $variant, self => $crate::ir::IrNode::$variant(Box::new(self)));
    };
    (@single $ty:ident => $pin:ty, $variant:ident, $self:ident => $into:expr $(, $produces:path)?) => {
        impl $crate::ir::IntoIrNode for $ty {
            fn into_node($self) -> $crate::ir::IrNode {
                $into
            }
        }
        impl $crate::hir_graph::TypedHirNode for $ty {
            type Outputs = $crate::pin::OutputPin<$pin>;
            fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                graph.add_atomic(self)
            }
        }
        impl $ty {
            /// The HirNode's single output pin descriptor (feeds `HirNode::output_pin_specs`).
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::pin::OutputPinSpec> {
                let spec = $crate::pin::OutputPinSpec::new(
                    "output",
                    <$pin as ::runtime::operations::prelude::WithDataType>::data_type(),
                );
                $(
                    let spec = spec.producing($produces(self));
                )?
                vec![spec]
            }
        }
    };
}
pub(crate) use impl_ir_node;

/// A named graph output: which inner producer it reads, and that producer's
/// type (captured by `set_output`/`add_output`, reported by `output_pin_specs()`).
#[derive(Debug, Clone)]
pub struct GraphOutput {
    pub name: String,
    pub from: OutputPinAddress,
    pub pin_type: PinType,
    /// What the unit's caller reads it as, where that is not what its
    /// producer gives: `insert_conversions` converts it as it would before
    /// an input accepting this (`compile_body`). `None`: read as it is.
    pub accepts: Option<AcceptedEncodings>,
}

/// A trait for intercepting the HirNode expansion lifecycle, allowing external
/// tools (like `tests/src/graph_dump.rs`) to trace which `IrNode`s came from which
/// composite `TypedHirNode`s. This keeps test-only visualization state out of
/// the compiler's production `IrGraph`.
pub trait IrGraphDebugger: std::any::Any + Send {
    fn push_group(&mut self, name: String, label: Option<String>, start_index: usize);
    fn pop_group(&mut self, end_index: usize);

    // Allow downcasting if needed.
    fn as_any(&self) -> &dyn std::any::Any;
}

impl std::fmt::Debug for dyn IrGraphDebugger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "IrGraphDebugger")
    }
}

#[derive(Debug, Clone, Default)]
pub struct IrGraph {
    /// Every IrNode - operations and sources alike, undistinguished (that is
    /// `codegen`'s job). Addressed by `NodeIndex` / `OutputPinAddress`.
    pub nodes: Vec<IrNode>,
    /// Named outputs; the first is the unit's primary output.
    pub outputs: Vec<GraphOutput>,
    /// Optional hook to track composite HirNode expansion boundaries (used by
    /// `tests` for graph visualization). `Arc<Mutex>` rather than `Rc<RefCell>` only so
    /// the graph stays `Send`, which handing it to a compile task needs.
    pub debugger: Option<std::sync::Arc<std::sync::Mutex<dyn IrGraphDebugger>>>,
    /// The UiNode each IrNode added inside [`Self::placing_for`] serves, which its ops' costs are
    /// attributed to (`OpOrigin::ui_node`).
    pub(crate) placed_for: HashMap<NodeIndex, AuthoredId>,
    /// The UiNode the IrNodes added now serve, inside [`Self::placing_for`].
    placing_for: Option<AuthoredId>,
    /// What each composition expanding into it decided to read baked, and why.
    pub(crate) bake_decisions: BakeDecisions,
    /// The debug options its compositions read, taken once for its compile ([`CompileDebugOptions`]).
    pub(crate) debug_options: CompileDebugOptions,
}

/// A pre-erased HirNode nests via `add_node` like any other; its output set is not
/// statically known, so the handle is the runtime-typed `OutputPins`.
impl IntoIrNode for IrNode {
    fn into_node(self) -> IrNode {
        self
    }
}

impl TypedHirNode for IrNode {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IrGraph {
    /// A fresh, empty graph. Populate it with `add_node` / `set_output` / etc.
    /// (Prefer `new()` over `default()` at call sites; see guidelines.)
    pub fn new() -> Self {
        Self::default()
    }

    /// The unit's render size: its parameter playing that role, declared after every other one
    /// the first time an expansion or a bake needs it - so a unit takes it only where something
    /// reads it.
    pub fn render_size(&mut self) -> OutputPin<DtyImageSize> {
        OutputPin::new(self.role_parameter(InheritedRole::render_size()).address)
    }

    /// The unit's parameter playing `role`, declared after every other one when it has none: what
    /// [`Self::render_size`] is for any role, and what a call passes a callee reading a role its
    /// interface does not list (`pass_roles_callees_read`). A parameter already playing another
    /// value of `role` (an `Audio` of another window) takes the merged value
    /// (`InheritedRole::merged_with`).
    pub(crate) fn role_parameter(&mut self, role: InheritedRole) -> OutputPin<TypedAtConstruction> {
        if let Some(parameter) = self.existing_role_parameter(&role) {
            if let Some(IrNode::Parameter(node)) = self.nodes.get_mut(parameter.address.node.0)
                && let Some(Role::Inherited(played)) = &mut node.role
            {
                *played = played.merged_with(&role);
            }
            return parameter;
        }
        let next_index = (self.nodes.iter())
            .filter_map(|node| match node {
                IrNode::Parameter(parameter) => Some(parameter.index + 1),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let parameter = HirParameterDyn::new(next_index, role_input(&role).pin_type())
            .with_role(Role::Inherited(role));
        self.add_node(parameter)
    }

    /// The unit's parameter playing `role`, of any value of it (`InheritedRole::is_same_role_as`),
    /// where it has one already.
    pub(crate) fn existing_role_parameter(
        &self,
        role: &InheritedRole,
    ) -> Option<OutputPin<TypedAtConstruction>> {
        for (index, node) in self.nodes.iter().enumerate() {
            let IrNode::Parameter(parameter) = node else {
                continue;
            };
            if (parameter.role.as_ref().and_then(Role::inherited))
                .is_some_and(|played| played.is_same_role_as(role))
            {
                return Some(OutputPin::new_typed(
                    OutputPinAddress {
                        node: NodeIndex(index),
                        output: 0,
                    },
                    parameter.pin_type.clone(),
                ));
            }
        }
        None
    }

    /// Expand `node` into this graph - **one syntax for every HirNode**, atomic or
    /// composite - returning that HirNode's own `Outputs`: an `OutputPin<T>` for a
    /// single statically-typed output, `()` for a sink, `OutputPins` when the
    /// output set is build-time-variable, `Result<..>` for a composite. Sources
    /// whose data type is value-dependent are built with `HirParameterDyn::new` or
    /// `HirConstant::new`, a stored value's read by `HirGraph::stored_read` - never by hand-rolling the
    /// erased `IrNode::*Source` payload. See `94-Typed Node Creation.md` and
    /// `108-Pin-Model Overhaul.md`.
    pub fn add_node<N: TypedHirNode>(&mut self, node: N) -> N::Outputs {
        let name = utils::short_type_name::<N>();
        // Do not wrap atomic IrNodes in their own groups.
        let is_atomic = name == "IrNode";

        let label = node.label().map(String::from);
        if !is_atomic && let Some(ref dbg) = self.debugger {
            utils::lock(dbg).push_group(name.to_string(), label, self.nodes.len());
        }

        let res = node.expand_into(self);

        if !is_atomic && let Some(ref dbg) = self.debugger {
            utils::lock(dbg).pop_group(self.nodes.len());
        }
        res
    }

    /// Append the atomic `node`, handing back its outputs as
    /// `HirGraph::add_node` does: what every atomic's `expand_into` is.
    pub(crate) fn add_atomic<N>(&mut self, node: N) -> <N::Outputs as AddressedOutputs<N>>::Handle
    where
        N: IntoIrNode + TypedHirNode,
        N::Outputs: AddressedOutputs<N>,
    {
        let index = NodeIndex(self.nodes.len());
        let outputs = N::Outputs::at_address(index, &node);
        self.nodes.push(node.into_node());
        if let Some(site) = self.placing_for {
            self.placed_for.insert(index, site);
        }
        outputs
    }

    /// What `add` adds, each IrNode serving `site` - the UiNode whose function they bake or
    /// render, where a call returned that function here: an IrNode composing it has no call of
    /// its own to say so (`OpOrigin::ui_node`). Inside another, the outer one's UiNode stands.
    pub(crate) fn placing_for<T>(
        &mut self,
        site: Option<AuthoredId>,
        add: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let outer = self.placing_for;
        self.placing_for = outer.or(site);
        let added = add(self);
        self.placing_for = outer;
        added
    }

    /// Records `decision`, of whether a composition reads the function `producer` outputs baked -
    /// evaluated `evaluations_per_point` times per point of its reader, at `cost` an evaluation -
    /// for whoever shows it ([`RecordedBake`]): the UiNode it serves, or that placed the call
    /// returning it.
    pub(crate) fn record_bake(
        &mut self,
        producer: OutputPinAddress,
        evaluations_per_point: f64,
        cost: f64,
        decision: BakeDecision,
    ) -> Result<()> {
        let node = (self.nodes.get(producer.node.0)).with_internal_context(|| {
            format!("recording the bake of IrNode {}, none", producer.node.0)
        })?;
        let returned_by = match node {
            IrNode::CapturedFunction(captured) => captured.returned_by,
            _ => None,
        };
        let ui_node = (self.placed_for.get(&producer.node).copied()).or(returned_by);
        let label = (node.label()).map_or_else(|| node.display_name(), str::to_owned);
        self.bake_decisions.record(RecordedBake {
            ui_node,
            function_label: label,
            evaluations_per_point,
            cost,
            decision,
        });
        Ok(())
    }

    /// The units its IrNodes call, each compiled on its own: what `codegen`
    /// starts compiling before it lowers the graph.
    pub fn callees(&self) -> impl Iterator<Item = Callee> {
        self.nodes.iter().flat_map(HirNode::callees)
    }

    /// The graph's primary output producer address (first named output), if any.
    pub fn output(&self) -> Option<OutputPinAddress> {
        self.outputs.first().map(|output| output.from)
    }

    /// Set the single (primary) output, named `"output"`. For a graph with
    /// several named outputs, use `add_output`.
    pub fn set_output(&mut self, output: impl IntoOutputPin) {
        self.outputs.clear();
        self.add_output("output", output);
    }

    /// Add a named output producer (for a graph exposing several outputs).
    pub fn add_output(&mut self, name: impl Into<String>, output: impl IntoOutputPin) {
        let output = output.into_output_pin();
        self.outputs.push(GraphOutput {
            name: name.into(),
            from: output.address,
            pin_type: output.pin_type(),
            accepts: None,
        });
    }
}
