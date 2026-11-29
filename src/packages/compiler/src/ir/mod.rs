//! The intermediate graph (`IrGraph`): one compilation unit's flat
//! `Vec<IrNode>`, operations and sources alike, with no distinction between
//! them (that is `codegen`'s job). It is **terminal**: produced by expansion,
//! consumed by codegen, never nested in another graph and never expanded again -
//! the nestable, editable form is `data_graph::DataGraph`.
//!
//! An `IrNode` is one of the `ir_nodes` atomics, erased into this enum; nothing
//! else reaches an `IrGraph`, which is why the composites (`gpu_helpers`,
//! `image`, `renderer_3d` and `text`) live outside this module. An `IrGraph`'s
//! `DtnParameterDyn`s are its `Function`'s **parameters**, read through
//! `Operand::Parameter`, which the container supplies per call.
//!
//! See `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`,
//! `105-Graph as Node and Ir Wrapper.md` (the graph-as-DataNode model; its `Ir`
//! wrapper is gone - a unit's stored values are declared by the
//! stored reads that read them (`DataGraph::stored_read`), and land on its `Function`),
//! `108-Pin-Model Overhaul.md`, and `125-Multi-Output Operations.md`.

mod codegen;
mod ir_nodes;
mod mip_chains;
mod ubo_layout;
// Not exported: a graph reaches codegen only through `compile_unit`, past
// the passes it runs first.
pub(crate) use codegen::codegen;
pub(crate) use codegen::{Codegen, GeneratedNode, Lower, LowersTo};
// With the runtime prelude glob-imported below, a name defined on both sides is
// ambiguous and silently unreachable as `crate::ir::X`: a support type mirrored
// on both sides needs a different name on each.
/// With the DataNodes `compiler::ir::*` brings, what reaches their pins (`input_pin`).
pub use crate::pin::InputPinGroup;
pub use ir_nodes::*;
pub(crate) use mip_chains::place_mip_chains;
pub use ubo_layout::*;

use crate::Callee;
use crate::data_graph::{AddressedOutputs, DataNode, TypedDataNode};
use crate::pin::{
    InputPinView, IntoOutputPin, NodeIndex, OutputPinAddress, OutputPinSpec, OutputPins,
};
use runtime::operations::prelude::*;
use runtime::{NodeId, UiNodePath};
use slots::Accepts;
use utils::{OptionExt, Result};

/// Every atomic in the editable IR - operations and sources alike, with no
/// distinction between them (that is `codegen`'s job: operations become ordered
/// `Operation`s, sources become the resolved-on-reference pool).
#[derive(Debug, Clone, strum::IntoStaticStr)]
pub enum IrNode {
    // Operations.
    RenderPass(Box<DtnRenderPass>),
    // Boxed: same reason as `RenderPass` - it carries several fat IR pin vectors.
    ComputePass(Box<DtnComputePass>),
    StateRead(DtnStateReadDyn),
    StateWrite(DtnStateWriteDyn),
    // Boxed: the inline shader source / fat IR pins make them much larger than
    // the other variants.
    ShaderModule(Box<DtnShaderModule>),
    BindGroupLayout(DtnBindGroupLayout),
    // Boxed: 4 fat IR pins make it much larger than the other variants.
    Sampler(Box<DtnSampler>),
    RenderPipeline(Box<DtnRenderPipeline>),
    ComputePipeline(Box<DtnComputePipeline>),
    FlatColorImage(DtnFlatColorImage),
    FlatImage(DtnFlatImage),
    UninitializedDepth(DtnUninitializedDepth),
    UninitializedImage(DtnUninitializedImage),
    ZeroedBuffer(DtnZeroedBuffer),
    GrowBuffer(DtnGrowBuffer),
    UninitializedBuffer(DtnUninitializedBuffer),
    ColorAttachment(DtnColorAttachment),
    DepthStencilAttachment(DtnDepthStencilAttachment),
    LoadFile(DtnLoadFile),
    EmbeddedFile(DtnEmbeddedFile),
    DecodeImage(DtnDecodeImage),
    VertexBuffer(DtnVertexBuffer),
    IndexBuffer(DtnIndexBuffer),
    UniformBuffer(DtnUniformBuffer),
    MathExpression(DtnMathExpression),
    CompareNumbers(DtnCompareNumbers),
    EventWhen(DtnEventWhen),
    FloatToText(DtnFloatToText),
    TextTemplate(DtnTextTemplate),
    ParseFont(DtnParseFont),
    DefaultFont(DtnDefaultFont),
    ParseString(DtnParseString),
    // Boxed: it holds the Table it outputs, any number of columns.
    ParseCsv(Box<DtnParseCsv>),
    // Boxed: it holds the Table it outputs, any number of columns.
    ReadTable(Box<DtnReadTable>),
    KeepFirstElements(DtnKeepFirstElements),
    ElementCount(DtnElementCount),
    PoolSnapshot(Box<DtnPoolSnapshot>),
    PresizePool(Box<DtnPresizePool>),
    ReadBack(DtnReadBack),
    GatherElements(DtnGatherElements),
    SortByKeys(DtnSortByKeys),
    // Boxed: it holds the Table it sorts, any number of columns.
    SortOrder(Box<DtnSortOrder>),
    IndicesOfTrue(DtnIndicesOfTrue),
    // Boxed: it holds the Tables it pairs, any number of them.
    PairRows(Box<DtnPairRows>),
    // Boxed: its pins are a scene's, any number of them, and it holds the
    // Table it outputs.
    ForEachRow(Box<DtnForEachRow>),
    // Boxed: 5+ fat IR pins make them much larger than the other variants.
    PlainTextToRichText(Box<DtnPlainTextToRichText>),
    MarkdownToRichText(Box<DtnMarkdownToRichText>),
    AnimateTextFall(Box<DtnAnimateTextFall>),
    AnimateTextRotate(Box<DtnAnimateTextRotate>),
    AnimateTextScale(Box<DtnAnimateTextScale>),
    ShapeText(Box<DtnShapeText>),
    GenerateGlyphAtlas(Box<DtnGenerateGlyphAtlas>),
    TextMesher(Box<DtnTextMesher>),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    ResizeImage(Box<DtnResizeImage>),
    ConvertImage(Box<DtnConvertImage>),
    Mipmapped(Box<DtnMipmapped>),
    JoinImageEncodings(DtnJoinImageEncodings),
    ImageSize(DtnImageSize),
    SplitImageSize(DtnSplitImageSize),
    ImageSizeFromComponents(DtnImageSizeFromComponents),
    ColumnsToImage(DtnColumnsToImage),
    Convert(ConvertNode),
    CountFromInteger(DtnCountFromInteger),
    // Boxed: the pins plus the held scenes and transition make it the largest
    // variant by far.
    Switcher(Box<DtnSwitcher>),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    OrbitCamera(Box<DtnOrbitCamera>),
    // Boxed: it holds the Table it outputs, any number of columns.
    AudioInput(Box<DtnAudioInput>),
    Fft(DtnFft),
    AudioVolume(DtnAudioVolume),
    // Boxed: a call's pins are a scene's, any number of them.
    Call(Box<DtnCall>),
    // Boxed: it holds its two bodies.
    MatchOption(Box<DtnMatchOption>),
    // Boxed: a Bundle's members are any number of pins.
    Bundle(Box<DtnBundle>),
    // Boxed: its pin's type is the whole Bundle it reads a member of.
    BundleMember(Box<DtnBundleMember>),
    VideoPlayer(DtnVideoPlayer),
    // What enters the function from elsewhere, lowered to an `Operand`. The
    // varying-data-type ones pair a typed `Dtn*<T>` builder with a
    // `Dtn*Dyn` form that is both the erased payload stored here *and* a DataNode
    // you can `add_node` when the data type is only known at runtime.
    // See `139-Dynamically-Typed Source Nodes.md`.
    Constant(DtnConstantDyn),
    StoredRead(DtnStoredReadDyn),
    Parameter(DtnParameterDyn),
}

/// Run `$body` against the inner concrete DataNode of any `IrNode` variant.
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
            IrNode::ElementCount($node) => $body,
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
            IrNode::JoinImageEncodings($node) => $body,
            IrNode::ImageSize($node) => $body,
            IrNode::SplitImageSize($node) => $body,
            IrNode::ImageSizeFromComponents($node) => $body,
            IrNode::ColumnsToImage($node) => $body,
            IrNode::Convert($node) => $body,
            IrNode::CountFromInteger($node) => $body,
            IrNode::Switcher($node) => $body,
            IrNode::OrbitCamera($node) => $body,
            IrNode::AudioInput($node) => $body,
            IrNode::Fft($node) => $body,
            IrNode::AudioVolume($node) => $body,
            IrNode::Call($node) => $body,
            IrNode::MatchOption($node) => $body,
            IrNode::Bundle($node) => $body,
            IrNode::BundleMember($node) => $body,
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
    pub(crate) fn placed_by(&self) -> Option<NodeId> {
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

    /// The units the IrNode calls, each compiled on its own and linked when
    /// the IrNode lowers.
    fn callees(&self) -> Vec<&Callee> {
        match self {
            IrNode::Call(call) => vec![call.callee()],
            IrNode::ForEachRow(for_each_row) => vec![for_each_row.call.callee()],
            IrNode::Switcher(switcher) => switcher.callees(),
            IrNode::MatchOption(match_option) => vec![match_option.some(), match_option.none()],
            IrNode::StateRead(read) => vec![&read.state.seed],
            IrNode::StateWrite(write) => vec![&write.state.seed],
            IrNode::RenderPass(_)
            | IrNode::ComputePass(_)
            | IrNode::ShaderModule(_)
            | IrNode::BindGroupLayout(_)
            | IrNode::Sampler(_)
            | IrNode::RenderPipeline(_)
            | IrNode::ComputePipeline(_)
            | IrNode::FlatColorImage(_)
            | IrNode::FlatImage(_)
            | IrNode::UninitializedDepth(_)
            | IrNode::UninitializedImage(_)
            | IrNode::ZeroedBuffer(_)
            | IrNode::GrowBuffer(_)
            | IrNode::UninitializedBuffer(_)
            | IrNode::ColorAttachment(_)
            | IrNode::DepthStencilAttachment(_)
            | IrNode::LoadFile(_)
            | IrNode::EmbeddedFile(_)
            | IrNode::DecodeImage(_)
            | IrNode::VertexBuffer(_)
            | IrNode::IndexBuffer(_)
            | IrNode::UniformBuffer(_)
            | IrNode::MathExpression(_)
            | IrNode::CompareNumbers(_)
            | IrNode::EventWhen(_)
            | IrNode::FloatToText(_)
            | IrNode::TextTemplate(_)
            | IrNode::ParseFont(_)
            | IrNode::DefaultFont(_)
            | IrNode::ParseString(_)
            | IrNode::ParseCsv(_)
            | IrNode::ReadTable(_)
            | IrNode::KeepFirstElements(_)
            | IrNode::ElementCount(_)
            | IrNode::PoolSnapshot(_)
            | IrNode::PresizePool(_)
            | IrNode::ReadBack(_)
            | IrNode::GatherElements(_)
            | IrNode::SortByKeys(_)
            | IrNode::SortOrder(_)
            | IrNode::IndicesOfTrue(_)
            | IrNode::PairRows(_)
            | IrNode::PlainTextToRichText(_)
            | IrNode::MarkdownToRichText(_)
            | IrNode::AnimateTextFall(_)
            | IrNode::AnimateTextRotate(_)
            | IrNode::AnimateTextScale(_)
            | IrNode::ShapeText(_)
            | IrNode::GenerateGlyphAtlas(_)
            | IrNode::TextMesher(_)
            | IrNode::ResizeImage(_)
            | IrNode::ConvertImage(_)
            | IrNode::Mipmapped(_)
            | IrNode::JoinImageEncodings(_)
            | IrNode::ImageSize(_)
            | IrNode::SplitImageSize(_)
            | IrNode::ImageSizeFromComponents(_)
            | IrNode::ColumnsToImage(_)
            | IrNode::Convert(_)
            | IrNode::CountFromInteger(_)
            | IrNode::OrbitCamera(_)
            | IrNode::AudioInput(_)
            | IrNode::Fft(_)
            | IrNode::AudioVolume(_)
            | IrNode::VideoPlayer(_)
            | IrNode::Bundle(_)
            | IrNode::BundleMember(_)
            | IrNode::Constant(_)
            | IrNode::StoredRead(_)
            | IrNode::Parameter(_) => Vec::new(),
        }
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

impl DataNode for IrNode {
    fn label(&self) -> Option<&str> {
        with_node!(self, node => node.label())
    }
    fn set_label(&mut self, label: String) {
        with_node!(self, node => node.set_label(label))
    }
    fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        with_node!(self, node => node.output_pin_specs())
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

/// Erasure into the `IrNode` enum - how an *atomic* DataNode reaches the graph's
/// `Vec<IrNode>`. Generated by `impl_ir_node!`; a composite has none (it has no
/// single variant to be).
pub trait IntoIrNode {
    fn into_node(self) -> IrNode;
}

/// For an atomic DataNode: implements `IntoIrNode` (its `IrNode` enum variant),
/// `TypedDataNode` (the typed `add_node` handle) *and* the DataNode's
/// `output_pin_specs` descriptors, all from one output declaration - so the data
/// types are declared once, in the DataNode's own file. `boxed` wraps the enum
/// payload in a `Box`. Invoke it next to the struct, iff the type is an atomic
/// DataNode: that invocation *is* the atomic/composite distinction.
///
/// Two forms, by output shape:
/// - single output, from its pin type:
///   `impl_ir_node!(DtnImageSize => DtyImageSize, ImageSize);`
/// - several outputs, all statically typed and always present, from a
///   `#[derive(StaticOutputs)]` struct:
///   `impl_ir_node!(boxed DtnOrbitCamera => outputs OrbitCameraOutputs, OrbitCamera);`
///
/// A single output may add the encoding it produces, from a method of the
/// DataNode returning a `slots::Produces`, which the conversion pass reads
/// along the wires (`encodings::produced_encoding`):
/// `impl_ir_node!(DtnFlatColorImage => DtyColorImage, FlatColorImage, produces Self::produces);`
///
/// A single output typed when the DataNode is built - an image of its input's
/// kind, of its encoding's - is `typed`, its type the DataNode's
/// `DynOutputNode::data_type`:
/// `impl_ir_node!(DtnFlatImage => typed, FlatImage, produces Self::produces);`
///
/// The pin type must carry `WithDataType`, so no output is an image of no
/// kind (`DtyAnyImage`). A DataNode whose output *set* varies with its config
/// (`DtnRenderPass`) hand-writes these instead. See `108-Pin-Model Overhaul.md`.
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
        impl $crate::data_graph::TypedDataNode for $ty {
            type Outputs = $crate::pin::OutputPin<$crate::pin::TypedAtConstruction>;
            fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                graph.add_atomic(self)
            }
        }
        impl $ty {
            /// The DataNode's single output pin descriptor (feeds `DataNode::output_pin_specs`).
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::pin::OutputPinSpec> {
                let spec = $crate::pin::OutputPinSpec::new(
                    "output",
                    $crate::data_graph::DynOutputNode::data_type(self),
                );
                $(
                    let spec = spec.with_produces(vec![(::slots::MemberPath::root(), $produces(self))]);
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
        impl $crate::data_graph::TypedDataNode for $ty {
            type Outputs = $outputs;
            fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                graph.add_atomic(self)
            }
        }
        impl $ty {
            /// The DataNode's output pin descriptors, straight off its `Outputs`
            /// struct (feeds `DataNode::output_pin_specs`) - so the descriptors
            /// and the typed handle cannot disagree.
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::pin::OutputPinSpec> {
                <$outputs as $crate::data_graph::StaticOutputs>::descriptors()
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
        impl $crate::data_graph::TypedDataNode for $ty {
            type Outputs = $crate::pin::OutputPin<$pin>;
            fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                graph.add_atomic(self)
            }
        }
        impl $ty {
            /// The DataNode's single output pin descriptor (feeds `DataNode::output_pin_specs`).
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::pin::OutputPinSpec> {
                let spec = $crate::pin::OutputPinSpec::new(
                    "output",
                    <$pin as ::runtime::operations::prelude::WithDataType>::data_type(),
                );
                $(
                    let spec = spec.with_produces(vec![(::slots::MemberPath::root(), $produces(self))]);
                )?
                vec![spec]
            }
        }
    };
}
pub(crate) use impl_ir_node;

/// A named graph output: which inner producer it reads, and that producer's
/// data type (captured by `set_output`/`add_output`, reported by `output_pin_specs()`).
#[derive(Debug, Clone)]
pub struct GraphOutput {
    pub name: String,
    pub from: OutputPinAddress,
    pub data_type: DataType,
    /// What the unit's caller reads it as, where that is not what its
    /// producer gives: `insert_conversions` converts it as it would before
    /// an input accepting this (`compile_body`). `None`: read as it is.
    pub accepts: Option<Accepts>,
}

/// A trait for intercepting the DataNode expansion lifecycle, allowing external
/// tools (like `tests/src/graph_dump.rs`) to trace which `IrNode`s came from which
/// composite `TypedDataNode`s. This keeps test-only visualization state out of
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
    /// Optional hook to track composite DataNode expansion boundaries (used by
    /// `tests` for graph visualization). `Arc<Mutex>` rather than `Rc<RefCell>` only so
    /// the graph stays `Send`, which handing it to a compile task needs.
    pub debugger: Option<std::sync::Arc<std::sync::Mutex<dyn IrGraphDebugger>>>,
}

/// A pre-erased DataNode nests via `add_node` like any other; its output set is not
/// statically known, so the handle is the runtime-typed `OutputPins`.
impl IntoIrNode for IrNode {
    fn into_node(self) -> IrNode {
        self
    }
}

impl TypedDataNode for IrNode {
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

    /// Expand `node` into this graph - **one syntax for every DataNode**, atomic or
    /// composite - returning that DataNode's own `Outputs`: an `OutputPin<T>` for a
    /// single statically-typed output, `()` for a sink, `OutputPins` when the
    /// output set is build-time-variable, `Result<..>` for a composite. Sources
    /// whose data type is value-dependent are built with `DtnParameterDyn::new` or
    /// `DtnConstant::new`, a stored value's read by `DataGraph::stored_read` - never by hand-rolling the
    /// erased `IrNode::*Source` payload. See `94-Typed Node Creation.md` and
    /// `108-Pin-Model Overhaul.md`.
    pub fn add_node<N: TypedDataNode>(&mut self, node: N) -> N::Outputs {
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
    /// `DataGraph::add_node` does: what every atomic's `expand_into` is.
    pub(crate) fn add_atomic<N>(&mut self, node: N) -> <N::Outputs as AddressedOutputs<N>>::Handle
    where
        N: IntoIrNode + TypedDataNode,
        N::Outputs: AddressedOutputs<N>,
    {
        let outputs = N::Outputs::at_address(NodeIndex(self.nodes.len()), &node);
        self.nodes.push(node.into_node());
        outputs
    }

    /// The units its IrNodes call, each compiled on its own: what `codegen`
    /// starts compiling before it lowers the graph.
    pub fn callees(&self) -> impl Iterator<Item = &Callee> {
        self.nodes.iter().flat_map(IrNode::callees)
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
            data_type: output.data_type(),
            accepts: None,
        });
    }
}
