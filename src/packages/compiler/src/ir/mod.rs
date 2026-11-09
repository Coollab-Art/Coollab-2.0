//! The intermediate graph (`IrGraph`): one compilation unit's flat `Vec<IrNode>`
//! of nodes - operations and sources alike, with no distinction between them
//! (that is `codegen`'s job). It is **terminal**: produced by expansion,
//! consumed by codegen, never nested in another graph and never expanded again -
//! the nestable, editable form is `data_graph::DataGraph`.
//!
//! An `IrNode` is one of the `ir_nodes` atomics, erased into this enum; nothing
//! else reaches an `IrGraph`, which is why the composites (`gpu_helpers`, `isf`,
//! `shadertoy`) live outside this module. An `IrGraph`'s input pins are its
//! `Function`'s **parameters**, resolved at codegen: the producer a parent
//! wired when the graph is spliced in, or a `Source::GraphInput` the container
//! supplies per call at the top of its own unit.
//!
//! See `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`,
//! `105-Graph as Node and Ir Wrapper.md` (the graph-as-node model; its `Ir`
//! wrapper is gone - a unit's blackboard declarations now ride on the
//! `DtnVariable` nodes that read them, and land on its `Function`),
//! `108-Pin-Model Overhaul.md`, and `125-Multi-Output Operations.md`.

mod codegen;
mod ir_nodes;
mod ubo_layout;
pub use codegen::codegen;
pub(crate) use codegen::codegen_function;
// With the runtime prelude glob-imported below, a name defined on both sides is
// ambiguous and silently unreachable as `crate::ir::X`: a support type mirrored
// on both sides needs a different name on each.
pub use ir_nodes::*;
pub use ubo_layout::*;

use crate::data_graph::{DataNode, TypedDataNode};
use crate::pin::{
    InputPin, InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress, OutputPinSpec,
    OutputPins, StaticPinKind, TypedAtConstruction,
};
use runtime::operations::prelude::*;

/// Every node in the editable IR - operations and sources alike, with no
/// distinction between them (that is `codegen`'s job: operations become ordered
/// `Operation`s, sources become the resolved-on-reference pool, a nested
/// `Graph` is inlined away).
#[derive(Debug, Clone)]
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
    UninitializedDepth(DtnUninitializedDepth),
    UninitializedImage(DtnUninitializedImage),
    ZeroedBuffer(DtnZeroedBuffer),
    ColorAttachment(DtnColorAttachment),
    DepthStencilAttachment(DtnDepthStencilAttachment),
    LoadFile(DtnLoadFile),
    EmbeddedFile(DtnEmbeddedFile),
    DecodeImage(DtnDecodeImage),
    VertexBuffer(DtnVertexBuffer),
    IndexBuffer(DtnIndexBuffer),
    UniformBuffer(DtnUniformBuffer),
    MathExpression(DtnMathExpression),
    FloatToText(DtnFloatToText),
    TextTemplate(DtnTextTemplate),
    ParseFont(DtnParseFont),
    DefaultFont(DtnDefaultFont),
    ParseString(DtnParseString),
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
    ImageSize(DtnImageSize),
    ImageSizeComponent(DtnImageSizeComponent),
    ImageSizeFromComponents(DtnImageSizeFromComponents),
    MultiChannelBufferToImage(DtnMultiChannelBufferToImage),
    Convert(ConvertNode),
    ConvertTimeToFloat(DtnConvertTimeToFloat),
    ConvertFloatToInt(DtnConvertFloatToInt),
    // Boxed: the pins plus the held scenes and transition make it the largest
    // variant by far.
    Switcher(Box<DtnSwitcher>),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    OrbitCamera(Box<DtnOrbitCamera>),
    AudioInput(DtnAudioInput),
    Fft(DtnFft),
    AudioVolume(DtnAudioVolume),
    PerChannel(DtnPerChannel),
    // Boxed: a call's pins are a scene's, any number of them.
    Call(Box<DtnCall>),
    // Boxed: it holds its two bodies.
    MatchOption(Box<DtnMatchOption>),
    VideoPlayer(DtnVideoPlayer),
    // Sources. The varying-data-type ones pair a typed `Dtn*<T>` builder with a
    // `Dtn*Dyn` form that is both the erased payload stored here *and* a node
    // you can `add_node` when the data type is only known at runtime.
    // See `139-Dynamically-Typed Source Nodes.md`.
    Constant(DtnConstantDyn),
    Variable(DtnVariableDyn),
    RenderSize(DtnRenderSize),
    CurrentDate(DtnCurrentDate),
    GraphInput(DtnGraphInputDyn),
}

/// Run `$body` against the inner concrete node of any `IrNode` variant.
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
            IrNode::UninitializedDepth($node) => $body,
            IrNode::UninitializedImage($node) => $body,
            IrNode::ZeroedBuffer($node) => $body,
            IrNode::ColorAttachment($node) => $body,
            IrNode::DepthStencilAttachment($node) => $body,
            IrNode::LoadFile($node) => $body,
            IrNode::EmbeddedFile($node) => $body,
            IrNode::DecodeImage($node) => $body,
            IrNode::VertexBuffer($node) => $body,
            IrNode::IndexBuffer($node) => $body,
            IrNode::UniformBuffer($node) => $body,
            IrNode::MathExpression($node) => $body,
            IrNode::FloatToText($node) => $body,
            IrNode::TextTemplate($node) => $body,
            IrNode::ParseFont($node) => $body,
            IrNode::DefaultFont($node) => $body,
            IrNode::ParseString($node) => $body,
            IrNode::PlainTextToRichText($node) => $body,
            IrNode::MarkdownToRichText($node) => $body,
            IrNode::AnimateTextFall($node) => $body,
            IrNode::AnimateTextRotate($node) => $body,
            IrNode::AnimateTextScale($node) => $body,
            IrNode::ShapeText($node) => $body,
            IrNode::GenerateGlyphAtlas($node) => $body,
            IrNode::TextMesher($node) => $body,
            IrNode::ResizeImage($node) => $body,
            IrNode::ImageSize($node) => $body,
            IrNode::ImageSizeComponent($node) => $body,
            IrNode::ImageSizeFromComponents($node) => $body,
            IrNode::MultiChannelBufferToImage($node) => $body,
            IrNode::Convert($node) => $body,
            IrNode::ConvertTimeToFloat($node) => $body,
            IrNode::ConvertFloatToInt($node) => $body,
            IrNode::Switcher($node) => $body,
            IrNode::OrbitCamera($node) => $body,
            IrNode::AudioInput($node) => $body,
            IrNode::Fft($node) => $body,
            IrNode::AudioVolume($node) => $body,
            IrNode::PerChannel($node) => $body,
            IrNode::Call($node) => $body,
            IrNode::MatchOption($node) => $body,
            IrNode::VideoPlayer($node) => $body,
            IrNode::Constant($node) => $body,
            IrNode::Variable($node) => $body,
            IrNode::RenderSize($node) => $body,
            IrNode::CurrentDate($node) => $body,
            IrNode::GraphInput($node) => $body,
        }
    };
}

impl DataNode for IrNode {
    fn label(&self) -> Option<&str> {
        with_node!(self, node => node.label())
    }
    fn set_label(&mut self, label: String) {
        with_node!(self, node => node.set_label(label))
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        with_node!(self, node => node.input_pins())
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        with_node!(self, node => node.input_pins_mut())
    }
    fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        with_node!(self, node => node.output_pin_specs())
    }
}

/// Erasure into the `IrNode` enum - how an *atomic* node reaches the graph's
/// `Vec<IrNode>`. Generated by `impl_ir_node!`; a composite has none (it has no
/// single variant to be).
pub trait IntoIrNode {
    fn into_node(self) -> IrNode;
}

/// For an atomic node: implements `IntoIrNode` (its `IrNode` enum variant),
/// `TypedDataNode` (the typed `add_node` handle) *and* the node's
/// `output_pin_specs` descriptors, all from one output declaration - so the data
/// types are declared once, in the node's own file. `boxed` wraps the enum
/// payload in a `Box`. Invoke it next to the struct, iff the type is an atomic
/// node: that invocation *is* the atomic/composite distinction.
///
/// Two forms, by output shape:
/// - single output, from its pin type:
///   `impl_ir_node!(DtnImageSize => DtyImageSize, ImageSize);`
/// - several outputs, all statically typed and always present, from a
///   `#[derive(StaticOutputs)]` struct:
///   `impl_ir_node!(boxed DtnOrbitCamera => outputs OrbitCameraOutputs, OrbitCamera);`
///
/// A node whose output *set* varies with its config (`DtnRenderPass`) or whose
/// output type is only known at runtime (`DtnConvertTo`, `IrGraph`) hand-writes
/// these instead. See `108-Pin-Model Overhaul.md`.
macro_rules! impl_ir_node {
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
                let index = graph.add_erased_node($crate::ir::IntoIrNode::into_node(self));
                <$outputs as $crate::data_graph::StaticOutputs>::at_node(index)
            }
        }
        impl $ty {
            /// The node's output pin descriptors, straight off its `Outputs`
            /// struct (feeds `DataNode::output_pin_specs`) - so the descriptors
            /// and the typed handle cannot disagree.
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::pin::OutputPinSpec> {
                <$outputs as $crate::data_graph::StaticOutputs>::descriptors()
            }
        }
    };
    ($ty:ident => $pin:ty, $variant:ident) => {
        impl_ir_node!(@single $ty => $pin, $variant, self => $crate::ir::IrNode::$variant(self));
    };
    (boxed $ty:ident => $pin:ty, $variant:ident) => {
        impl_ir_node!(@single $ty => $pin, $variant, self => $crate::ir::IrNode::$variant(Box::new(self)));
    };
    (@single $ty:ident => $pin:ty, $variant:ident, $self:ident => $into:expr) => {
        impl $crate::ir::IntoIrNode for $ty {
            fn into_node($self) -> $crate::ir::IrNode {
                $into
            }
        }
        impl $crate::data_graph::TypedDataNode for $ty {
            type Outputs = $crate::pin::OutputPin<$pin>;
            fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                let index = graph.add_erased_node($crate::ir::IntoIrNode::into_node(self));
                $crate::pin::OutputPin::new($crate::pin::OutputPinAddress::new(index))
            }
        }
        impl $ty {
            /// The node's single output pin descriptor (feeds `DataNode::output_pin_specs`).
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::pin::OutputPinSpec> {
                vec![$crate::pin::OutputPinSpec::new(
                    "output",
                    <$pin as ::runtime::operations::prelude::WithDataType>::data_type(),
                )]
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
}

/// A trait for intercepting the node expansion lifecycle, allowing external tools
/// (like `tests/src/graph_dump.rs`) to trace which `IrNode`s came from which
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
    /// Every node - operations and sources alike, undistinguished (that is
    /// `codegen`'s job). Addressed by `NodeIndex` / `OutputPinAddress`.
    pub nodes: Vec<IrNode>,
    /// Named outputs. When this graph is used as a node (`IrNode::Graph`), these
    /// are its output pins; the top-level graph presents them as the program
    /// outputs (the runtime uses the first as primary).
    pub outputs: Vec<GraphOutput>,
    /// Named, dynamically-typed input pins the parent feeds when this graph is
    /// used as a node. `DtnGraphInput` nodes inside the body read them by index;
    /// each pin's `from` (set by the parent) is the external producer. This is
    /// the Input/Output unification: the pin is an input from outside and (via
    /// `DtnGraphInput`) a producer from inside.
    pub inputs: Vec<InputPin<TypedAtConstruction>>,
    /// Shown as the node's label when this graph is used as a node.
    pub label: Option<String>,

    /// Optional hook to track composite node expansion boundaries (used by `tests`
    /// for graph visualization). `Arc<Mutex>` rather than `Rc<RefCell>` only so
    /// the graph stays `Send`, which handing it to a compile task needs.
    pub debugger: Option<std::sync::Arc<std::sync::Mutex<dyn IrGraphDebugger>>>,
}

impl DataNode for IrGraph {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn set_label(&mut self, label: String) {
        self.label = Some(label);
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.inputs.iter().map(|p| p as &dyn InputPinView).collect()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.inputs
            .iter_mut()
            .map(|p| p as &mut dyn InputPinView)
            .collect()
    }
    fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        self.outputs
            .iter()
            .map(|output| OutputPinSpec::new(output.name.clone(), output.data_type.clone()))
            .collect()
    }
}

/// A pre-erased node nests via `add_node` like any other; its output set is not
/// statically known, so the handle is the runtime-typed `OutputPins`.
impl IntoIrNode for IrNode {
    fn into_node(self) -> IrNode {
        self
    }
}

impl TypedDataNode for IrNode {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.add_erased_node(self.clone());
        OutputPins::of_node(index, &self)
    }
}

impl IrGraph {
    /// A fresh, empty graph. Populate it with `add_node` / `set_output` / etc.
    /// (Prefer `new()` over `default()` at call sites; see guidelines.)
    pub fn new() -> Self {
        Self::default()
    }

    /// Expand `node` into this graph - **one syntax for every node**, atomic or
    /// composite - returning that node's own `Outputs`: an `OutputPin<T>` for a
    /// single statically-typed output, `()` for a sink, `OutputPins` when the
    /// output set is build-time-variable, `Result<..>` for a composite. Sources
    /// whose data type is value-dependent are built with `DtnVariable::<T>::new`,
    /// `DtnGraphInput::<T>::new` or `DtnConstant::new` - never by hand-rolling the
    /// erased `IrNode::*Source` payload. See `94-Typed Node Creation.md` and
    /// `108-Pin-Model Overhaul.md`.
    pub fn add_node<N: TypedDataNode>(&mut self, node: N) -> N::Outputs {
        let name = std::any::type_name::<N>()
            .split("::")
            .last()
            .unwrap_or("Unknown");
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

    /// Append one already-erased node, returning where it landed. The primitive
    /// every atomic's `expand_into` is built on.
    pub(crate) fn add_erased_node(&mut self, node: IrNode) -> NodeIndex {
        let index = NodeIndex(self.nodes.len());
        self.nodes.push(node);
        index
    }

    /// Add a named, typed input pin, plus the `DtnGraphInput` source node that
    /// reads it from inside the body - returning that source's producer. From
    /// outside, the parent connects the pin by name like any other node's.
    pub fn add_input<T: WithDataType + StaticPinKind>(
        &mut self,
        name: impl Into<String>,
    ) -> OutputPin<T> {
        let slot = self.inputs.len();
        self.inputs.push(InputPin::new_typed(name, T::data_type()));
        self.add_node(DtnGraphInput::<T>::new(slot))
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
        });
    }
}
