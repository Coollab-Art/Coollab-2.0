//! The intermediate graph (`IrGraph`): one compilation unit's flat `Vec<IrNode>`
//! of nodes - operations and sources alike, with no distinction between them
//! (that is `codegen`'s job). It is **terminal**: produced by expansion,
//! consumed by codegen, never nested in another graph and never expanded again -
//! the nestable, editable form is `DataGraph`.
//!
//! The phases have exact names:
//!
//! ```text
//!                     compiler                      |            runtime
//! DataGraph --expand--> IrGraph --codegen--> RtFunctionDesc --instantiate--> RtFunction
//! ```
//!
//! **expand** turns a node into nodes in an `IrGraph` (a composite becomes
//! atomics) - that is what `graph.add_node(node)` does, for every node;
//! **codegen** turns one built graph into the executable desc; **`compile`** is
//! the composition, run once per compilation unit (the root, plus each *gated*
//! container, which `codegen` re-enters `compile` for). **Compilation ends at
//! the desc** - instantiation is the runtime's side of the `Desc` boundary, not
//! a compiler phase.
//!
//! Each node is a concrete type implementing `DataNode` (its pin surface, from
//! `#[derive(DataNode)]`) plus `TypedDataNode` (the one `expand_into` it
//! writes); `add_node` hands back that node's own `Outputs` - `OutputPin<T>` for
//! a single statically-typed output, a struct of named `OutputPin`s for a fixed
//! set of several, `OutputPins` (explicit selection) when the output set is
//! build-time-variable, `()` for a sink, `Result<..>` for a
//! composite. A producer is always a typed `OutputPin` handle (the bare
//! `OutputPinAddress` is only the stored edge address). An `IrGraph`'s boundary
//! inputs are its `RtFunction`'s **parameters**, resolved at codegen: the
//! producer a parent wired when the graph is spliced in, or a
//! `Source::GraphInput` the container supplies per call at the top of its own
//! unit. See `85-IrGraph and OpList.md`,
//! `92-IR Layer in Compiler.md` (why this lives in `compiler-backend`),
//! `105-Graph as Node and Ir Wrapper.md` (the boundary-port model; its `Ir`
//! wrapper is gone - a unit's blackboard declarations now ride on the
//! `DtnVariable` nodes that read them, and land on its `RtFunctionDesc`),
//! `108-Pin-Model Overhaul.md`, and `125-Multi-Output Operations.md`.

mod bind_group_layout;
mod codegen;
mod data_graph;
mod ir_nodes;
mod pin;
mod ubo_layout;
pub use bind_group_layout::*;
pub use codegen::codegen;
pub use data_graph::DataGraph;
pub use ir_nodes::*;
pub use pin::connected_pin;
pub use pin::{
    ConnectInto, InputPin, InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress,
    StaticOutputPin, StaticPinKind, TypedAtConstruction,
};
pub use ubo_layout::*;

use runtime::operations::prelude::*;
use utils::Result;

/// A producer's output, for the editor to enumerate; the data type lets the UI
/// color/validate the pin.
#[derive(Debug, Clone)]
pub struct OutputPinSpec {
    pub name: String,
    pub data_type: DataType,
}

impl OutputPinSpec {
    pub fn new(name: impl Into<String>, data_type: DataType) -> Self {
        Self {
            name: name.into(),
            data_type,
        }
    }
}

/// Derives everything a node needs beyond its own `expand_into`: this trait's
/// whole impl, plus the pin constructors. Re-exported here so `use ir::DataNode`
/// brings in the trait and its derive together (they live in separate namespaces),
/// and `ir_derive` stays an implementation detail of this crate.
pub use ir_derive::DataNode;

/// A node whose pins carry `Data` - the trait shared by every node, atomic
/// (`IrNode` delegates to the inner node) and composite alike.
/// Anything generic over nodes (the editor, the variables plugger) takes this
/// and treats both families alike: enumerate/wire pins without knowing the
/// concrete type. Named for the data-flow node family - the planned v1-style
/// nodes (semantic-typed pins, edges as expression composition) carry no `Data`
/// and will not implement it.
pub trait DataNode: std::fmt::Debug {
    fn label(&self) -> Option<&str>;
    fn input_pins(&self) -> Vec<&dyn InputPinView>;
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView>;
    fn output_pin_specs(&self) -> Vec<OutputPinSpec>;

    fn input_pin(&mut self, name: &str) -> Result<PinConnector<'_>> {
        let pin = self
            .input_pins_mut()
            .into_iter()
            .find(|pin| pin.name() == name);
        match pin {
            Some(pin) => Ok(PinConnector { pin }),
            None => Err(format!("input_pin: no pin named '{name}'").into()),
        }
    }
}

/// Every node in the editable IR - operations and sources alike, with no
/// distinction between them (that is `codegen`'s job: operations become ordered
/// `OperationDesc`s, sources become the resolved-on-reference pool, a nested
/// `Graph` is inlined away).
#[derive(Debug, Clone)]
pub enum IrNode {
    // Operations.
    RenderPass(Box<DtnRenderPass>),
    FrameHistoryRead(DtnFrameHistoryRead),
    FrameHistoryWrite(DtnFrameHistoryWrite),
    // Boxed: the inline shader source / fat IR pins make them much larger than
    // the other variants.
    ShaderModule(Box<DtnShaderModule>),
    BindGroupLayout(DtnBindGroupLayout),
    BindGroup(DtnBindGroup),
    // Boxed: 4 fat IR pins make it much larger than the other variants.
    Sampler(Box<DtnSampler>),
    RenderPipeline(Box<DtnRenderPipeline>),
    FlatColorImage(DtnFlatColorImage),
    UninitializedDepth(DtnUninitializedDepth),
    UninitializedImage(DtnUninitializedImage),
    ColorAttachment(DtnColorAttachment),
    DepthStencilAttachment(DtnDepthStencilAttachment),
    LoadImage(DtnLoadImage),
    LoadImageFromMemory(DtnLoadImageFromMemory),
    VertexBuffer(DtnVertexBuffer),
    VertexBufferLayout(DtnVertexBufferLayout),
    IndexBuffer(DtnIndexBuffer),
    UniformBuffer(DtnUniformBuffer),
    MathExpression(DtnMathExpression),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    ResizeImage(Box<DtnResizeImage>),
    ImageSize(DtnImageSize),
    ImageSizeComponent(DtnImageSizeComponent),
    ImageSizeFromComponents(DtnImageSizeFromComponents),
    MultiChannelBufferToImage(DtnMultiChannelBufferToImage),
    Convert(ConvertNode),
    ConvertTimeToFloat(DtnConvertTimeToFloat),
    ConvertFloatToUint(DtnConvertFloatToUint),
    Switcher(DtnSwitcher),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    OrbitCamera(Box<DtnOrbitCamera>),
    AudioInput(DtnAudioInput),
    Fft(DtnFft),
    AudioVolume(DtnAudioVolume),
    PerChannel(DtnPerChannel),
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
            IrNode::FrameHistoryRead($node) => $body,
            IrNode::FrameHistoryWrite($node) => $body,
            IrNode::ShaderModule($node) => $body,
            IrNode::BindGroupLayout($node) => $body,
            IrNode::BindGroup($node) => $body,
            IrNode::Sampler($node) => $body,
            IrNode::RenderPipeline($node) => $body,
            IrNode::FlatColorImage($node) => $body,
            IrNode::UninitializedDepth($node) => $body,
            IrNode::UninitializedImage($node) => $body,
            IrNode::ColorAttachment($node) => $body,
            IrNode::DepthStencilAttachment($node) => $body,
            IrNode::LoadImage($node) => $body,
            IrNode::LoadImageFromMemory($node) => $body,
            IrNode::VertexBuffer($node) => $body,
            IrNode::VertexBufferLayout($node) => $body,
            IrNode::IndexBuffer($node) => $body,
            IrNode::UniformBuffer($node) => $body,
            IrNode::MathExpression($node) => $body,
            IrNode::ResizeImage($node) => $body,
            IrNode::ImageSize($node) => $body,
            IrNode::ImageSizeComponent($node) => $body,
            IrNode::ImageSizeFromComponents($node) => $body,
            IrNode::MultiChannelBufferToImage($node) => $body,
            IrNode::Convert($node) => $body,
            IrNode::ConvertTimeToFloat($node) => $body,
            IrNode::ConvertFloatToUint($node) => $body,
            IrNode::Switcher($node) => $body,
            IrNode::OrbitCamera($node) => $body,
            IrNode::AudioInput($node) => $body,
            IrNode::Fft($node) => $body,
            IrNode::AudioVolume($node) => $body,
            IrNode::PerChannel($node) => $body,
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

/// **The one insertion method every node writes.** Expanding a node means
/// putting it into a graph: an atomic pushes its single `IrNode`, a composite
/// appends the many nodes it stands for. `Outputs` is what the caller gets back,
/// per node: `OutputPin<T>` for a single statically-typed output, `()` for a
/// sink (`DtnFrameHistoryWrite`), `OutputPins` when the output *set* is only
/// known at build time (a render pass, a graph), and `Result<..>` for a
/// composite, whose expansion can fail. Keeping it an associated type is what
/// makes `pin.connect(graph.add_node(node))` a *compile*-time type check.
///
/// A node with several outputs that are *all* statically typed and always
/// present uses its own struct of named `OutputPin<T>` fields instead
/// (`OrbitCameraOutputs`) - `OutputPins` is for a varying output *set*, not
/// merely for more than one output. Such a struct carries
/// `#[derive(StaticOutputs)]`, which derives everything the four shapes above
/// implement by hand, from the fields alone.
/// See `135-Dtn Nodes and Compiler Phases.md`, `94-Typed Node Creation.md`,
/// `104-Zero-Output IrNodes.md`, `108-Pin-Model Overhaul.md`, and
/// `117-Typed Producers.md`.
pub trait TypedDataNode: DataNode {
    type Outputs;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs;
}

/// The object-safe erased form of `TypedDataNode`, letting a container hold a
/// `Box<dyn ErasedDataNode>` of any node. **Nobody implements this by hand** - the
/// blanket impl below derives it from the one `expand_into` a node writes.
/// It cannot be merged into `TypedDataNode`, whose associated `Outputs` would
/// have to be specified to name a `dyn` of it - see
/// `135-Dtn Nodes and Compiler Phases.md`.
pub trait ErasedDataNode: DataNode {
    fn expand_into_dyn(self: Box<Self>, graph: &mut IrGraph) -> Result<OutputPins>;
    /// `IrNode`/`IrGraph` and `DataGraph` all want `Clone`, and a
    /// `Box<dyn ErasedDataNode>` field breaks the derive - hence this (and the
    /// `Debug` supertrait on `DataNode`). The alternative, `Arc`, would give up
    /// mutation. Provided by the blanket impl; no node writes it.
    fn clone_box(&self) -> Box<dyn ErasedDataNode>;
}

impl<N> ErasedDataNode for N
where
    N: TypedDataNode + Clone + 'static,
    N::Outputs: ErasedOutputs,
{
    fn expand_into_dyn(self: Box<Self>, graph: &mut IrGraph) -> Result<OutputPins> {
        (*self).expand_into(graph).erase()
    }
    fn clone_box(&self) -> Box<dyn ErasedDataNode> {
        Box::new(self.clone())
    }
}

/// Erases any `TypedDataNode::Outputs` shape into the universal named producer
/// set. Implemented once per *shape*, never per node.
pub trait ErasedOutputs {
    fn erase(self) -> Result<OutputPins>;
}

impl<K: PinKind> ErasedOutputs for OutputPin<K> {
    fn erase(self) -> Result<OutputPins> {
        Ok(OutputPins::new(vec![(
            "output".to_owned(),
            self.into_output_pin(),
        )]))
    }
}

/// A sink node produces nothing.
impl ErasedOutputs for () {
    fn erase(self) -> Result<OutputPins> {
        Ok(OutputPins::default())
    }
}

impl ErasedOutputs for OutputPins {
    fn erase(self) -> Result<OutputPins> {
        Ok(self)
    }
}

/// A composite's fallible expansion.
impl<T: ErasedOutputs> ErasedOutputs for Result<T> {
    fn erase(self) -> Result<OutputPins> {
        self?.erase()
    }
}

/// A node's outputs when the output *set* is fixed at compile time: a struct of
/// named `OutputPin<Dty*>` fields, so a consumer writes `outputs.view_proj`
/// instead of `output_pin_named("view_proj")?.try_typed()?`. `descriptors()` is
/// an associated fn because `output_pin_specs()` must answer *before* expansion,
/// when no `Outputs` value exists yet.
///
/// **Never implemented by hand** - `#[derive(StaticOutputs)]` derives it from the
/// fields, along with `ErasedOutputs` and `AddressedOutputs`, so a name, a data
/// type and an output slot are each declared exactly once (the field's
/// identifier, its type, its position). That is what makes "one producer per
/// declared output" structural rather than a convention. A node then reaches
/// these through `impl_ir_node!`'s multi-output form.
/// See `142-Typed Multi-Output Nodes.md`.
pub trait StaticOutputs: ErasedOutputs + Sized {
    fn descriptors() -> Vec<OutputPinSpec>;
    fn at_node(node: NodeIndex) -> Self;
}

/// Re-exported beside the trait so `use ir::StaticOutputs` brings in both
/// (they live in separate namespaces), as with `DataNode` above.
pub use ir_derive::StaticOutputs;

/// The node-insertion surface `IrGraph` and `DataGraph` share: adding a node
/// whose output is a single statically-typed pin - all a helper that only builds
/// atomics needs. Lets one such helper serve both a composite's `expand_into`
/// (which holds an `IrGraph`) and a caller authoring a `DataGraph`.
///
/// Deliberately narrow: the two `add_node`s differ for a *composite*, whose
/// `IrGraph` insertion expands (and so can fail) while its `DataGraph` insertion
/// defers, so there is no honest shared signature for that case.
/// See `138-Variable Declarations on Nodes.md`.
pub trait GraphBuilder {
    fn add_node<N, K>(&mut self, node: N) -> OutputPin<K>
    where
        N: TypedDataNode<Outputs = OutputPin<K>> + Clone + 'static,
        K: StaticPinKind;
}

impl GraphBuilder for IrGraph {
    fn add_node<N, K>(&mut self, node: N) -> OutputPin<K>
    where
        N: TypedDataNode<Outputs = OutputPin<K>> + Clone + 'static,
        K: StaticPinKind,
    {
        IrGraph::add_node(self, node)
    }
}

impl GraphBuilder for DataGraph {
    fn add_node<N, K>(&mut self, node: N) -> OutputPin<K>
    where
        N: TypedDataNode<Outputs = OutputPin<K>> + Clone + 'static,
        K: StaticPinKind,
    {
        DataGraph::add_node(self, node)
    }
}

/// A source with exactly one output whose data type is a runtime value rather
/// than a `Dty*` marker, so its producer is `TypedAtConstruction` and the *node*
/// is the only thing that knows the type. Implemented by the `Dtn*Dyn` sources.
/// See `139-Dynamically-Typed Source Nodes.md`.
pub trait DynSourceNode {
    fn data_type(&self) -> DataType;
}

/// Rebuilds a node's `Outputs` shape from the address it was stored at, *before*
/// it expands - what a `DataGraph` hands back, since it keeps its children
/// unexpanded. Implemented once per shape, never per node, mirroring
/// `ErasedOutputs`. `Result<..>` unwraps: nothing has expanded yet, so nothing
/// can have failed, and the caller shouldn't write an always-`Ok` `?`.
///
/// Parameterized by the node so an impl can *ask* it for what only it knows -
/// which is what lets a dynamically-typed source hand back a single
/// `OutputPin<TypedAtConstruction>` rather than a producer set, with no invented
/// fallback data type. See `139-Dynamically-Typed Source Nodes.md`.
pub trait AddressedOutputs<N> {
    type Handle;
    fn at_address(index: NodeIndex, node: &N) -> Self::Handle;
}

impl<N, K: StaticPinKind> AddressedOutputs<N> for OutputPin<K> {
    type Handle = OutputPin<K>;
    fn at_address(index: NodeIndex, _node: &N) -> Self::Handle {
        OutputPin::new(OutputPinAddress::new(index))
    }
}

/// No overlap with the `StaticPinKind` impl above: `TypedAtConstruction`
/// deliberately isn't one (its `Stored` is a `DataType`, not `()`), so the two
/// `Self` types are disjoint.
impl<N: DynSourceNode> AddressedOutputs<N> for OutputPin<TypedAtConstruction> {
    type Handle = OutputPin<TypedAtConstruction>;
    fn at_address(index: NodeIndex, node: &N) -> Self::Handle {
        OutputPin::new_typed(OutputPinAddress::new(index), node.data_type())
    }
}

/// A sink node produces nothing.
impl<N> AddressedOutputs<N> for () {
    type Handle = ();
    fn at_address(_index: NodeIndex, _node: &N) -> Self::Handle {}
}

impl<N: DataNode> AddressedOutputs<N> for OutputPins {
    type Handle = OutputPins;
    fn at_address(index: NodeIndex, node: &N) -> Self::Handle {
        OutputPins::of_node(index, node)
    }
}

impl<N, T: AddressedOutputs<N>> AddressedOutputs<N> for Result<T> {
    type Handle = T::Handle;
    fn at_address(index: NodeIndex, node: &N) -> Self::Handle {
        T::at_address(index, node)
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
/// - single output, from one data-type token:
///   `impl_ir_node!(DtnImageSize => ImageSize, ImageSize);`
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
    ($ty:ident => $data_type:ident, $variant:ident) => {
        impl_ir_node!(@impl $ty => $data_type, $variant, self => $crate::ir::IrNode::$variant(self));
    };
    (boxed $ty:ident => $data_type:ident, $variant:ident) => {
        impl_ir_node!(@impl $ty => $data_type, $variant, self => $crate::ir::IrNode::$variant(Box::new(self)));
    };
    (@multi $ty:ident => $outputs:ty, $variant:ident, $self:ident => $into:expr) => {
        impl $crate::ir::IntoIrNode for $ty {
            fn into_node($self) -> $crate::ir::IrNode {
                $into
            }
        }
        impl $crate::ir::TypedDataNode for $ty {
            type Outputs = $outputs;
            fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                let index = graph.push($crate::ir::IntoIrNode::into_node(self));
                <$outputs as $crate::ir::StaticOutputs>::at_node(index)
            }
        }
        impl $ty {
            /// The node's output pin descriptors, straight off its `Outputs`
            /// struct (feeds `DataNode::output_pin_specs`) - so the descriptors
            /// and the typed handle cannot disagree.
            pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::ir::OutputPinSpec> {
                <$outputs as $crate::ir::StaticOutputs>::descriptors()
            }
        }
    };
    (@impl $ty:ident => $data_type:ident, $variant:ident, $self:ident => $into:expr) => {
        pastey::paste! {
            impl $crate::ir::IntoIrNode for $ty {
                fn into_node($self) -> $crate::ir::IrNode {
                    $into
                }
            }
            impl $crate::ir::TypedDataNode for $ty {
                type Outputs = $crate::ir::OutputPin<[<Dty $data_type>]>;
                fn expand_into(self, graph: &mut $crate::ir::IrGraph) -> Self::Outputs {
                    let index = graph.push($crate::ir::IntoIrNode::into_node(self));
                    $crate::ir::OutputPin::new($crate::ir::OutputPinAddress::new(index))
                }
            }
            impl $ty {
                /// The node's single output pin descriptor (feeds `DataNode::output_pin_specs`).
                pub(crate) fn output_pin_specs_impl(&self) -> Vec<$crate::ir::OutputPinSpec> {
                    vec![$crate::ir::OutputPinSpec::new("output", DataType::$data_type)]
                }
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

#[derive(Debug, Clone, Default)]
pub struct IrGraph {
    /// Every node - operations and sources alike, undistinguished (that is
    /// `codegen`'s job). Addressed by `NodeIndex` / `OutputPinAddress`.
    pub nodes: Vec<IrNode>,
    /// Named outputs. When this graph is used as a node (`IrNode::Graph`), these
    /// are its output pins; the top-level graph presents them as the program
    /// outputs (the runtime uses the first as primary).
    pub outputs: Vec<GraphOutput>,
    /// Named, dynamically-typed boundary inputs the parent feeds when this graph
    /// is used as a node. `DtnGraphInput` nodes inside the body read them by
    /// index; each port's `from` (set by the parent) is the external producer.
    /// This is the Input/Output unification: a boundary input is an input pin
    /// from outside and (via `DtnGraphInput`) a producer from inside.
    pub inputs: Vec<InputPin<TypedAtConstruction>>,
    /// Shown as the node's label when this graph is used as a node.
    pub label: Option<String>,
}

impl DataNode for IrGraph {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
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
            .map(|output| OutputPinSpec::new(output.name.clone(), output.data_type))
            .collect()
    }
}

/// A node's outputs as a named producer set - what inserting a node whose
/// output set is only known at build time hands back (a render pass, one image
/// per color attachment added; a graph; a composite whose outputs depend on its
/// input data). Address-free by construction: each entry is already a producer,
/// so it serves a multi-output *composite* - whose outputs sit at unrelated
/// addresses after expansion - as well as a multi-output atomic.
/// See `122-NodeHandle No Implicit Coercion.md` and, for the accessor names,
/// `137-Graph Builders as Nodes.md`.
#[derive(Debug, Clone, Default)]
pub struct OutputPins(Vec<(String, OutputPin<TypedAtConstruction>)>);

impl OutputPins {
    /// The outputs of a just-inserted node, in declaration order.
    pub fn of_node(node: NodeIndex, added: &dyn DataNode) -> Self {
        Self::at_node(node, &added.output_pin_specs())
    }

    /// One producer per declared output, addressed at `node`.
    pub fn at_node(node: NodeIndex, specs: &[OutputPinSpec]) -> Self {
        Self(
            specs
                .iter()
                .enumerate()
                .map(|(output, spec)| {
                    (
                        spec.name.clone(),
                        OutputPin::new_typed(OutputPinAddress { node, output }, spec.data_type),
                    )
                })
                .collect(),
        )
    }

    pub fn new(outputs: Vec<(String, OutputPin<TypedAtConstruction>)>) -> Self {
        Self(outputs)
    }

    /// The node's one output pin. A node exposing several must select one by
    /// name (`output_pin_named`); this errs unless there is exactly one.
    pub fn output_pin(&self) -> Result<OutputPin<TypedAtConstruction>> {
        match self.0.as_slice() {
            [(_, producer)] => Ok(*producer),
            outputs => Err(format!(
                "output_pin() needs exactly one output but the node has {}; select one with output_pin_named(name)",
                outputs.len()
            )
            .into()),
        }
    }

    /// The output pin named `name`. Errs if there is none.
    pub fn output_pin_named(&self, name: &str) -> Result<OutputPin<TypedAtConstruction>> {
        self.0
            .iter()
            .find(|(output_name, _)| output_name == name)
            .map(|(_, producer)| *producer)
            .ok_or_else(|| format!("no output named '{name}'").into())
    }

    /// The output at slot `index` (the order `output_pin_specs()` declares).
    pub fn at(&self, index: usize) -> Result<OutputPin<TypedAtConstruction>> {
        self.0
            .get(index)
            .map(|(_, producer)| *producer)
            .ok_or_else(|| {
                format!(
                    "output slot {index} is out of range ({} outputs)",
                    self.0.len()
                )
                .into()
            })
    }

    /// Names and data types, for checking against a node's declared `output_pin_specs()`.
    pub fn specs(&self) -> Vec<OutputPinSpec> {
        self.0
            .iter()
            .map(|(name, producer)| OutputPinSpec::new(name.clone(), producer.data_type()))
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
        let index = graph.push(self.clone());
        OutputPins::of_node(index, &self)
    }
}

impl Clone for Box<dyn ErasedDataNode> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

impl DataNode for Box<dyn ErasedDataNode> {
    fn label(&self) -> Option<&str> {
        (**self).label()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        (**self).input_pins()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        (**self).input_pins_mut()
    }
    fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        (**self).output_pin_specs()
    }
}

/// A located input pin, handed out by `DataNode::input_pin` for fluent
/// by-name wiring: `node.input_pin("x")?.connect(producer)`. The dynamic
/// mirror of a fixed-arity node's typed pin field - always a valid pin
/// (existence is checked at lookup), so only the connect-time type check can
/// fail. See `106-Compile Functions Return IrNode.md`.
pub struct PinConnector<'a> {
    pin: &'a mut dyn InputPinView,
}

impl PinConnector<'_> {
    pub fn data_type(&self) -> DataType {
        self.pin.data_type()
    }

    pub fn connect(self, producer: impl IntoOutputPin) -> Result<()> {
        self.pin.connect(producer)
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
        node.expand_into(self)
    }

    /// Append one already-erased node, returning where it landed. The primitive
    /// every atomic's `expand_into` is built on.
    pub(crate) fn push(&mut self, node: IrNode) -> NodeIndex {
        let index = NodeIndex(self.nodes.len());
        self.nodes.push(node);
        index
    }

    /// Register a named, typed boundary input and add the `DtnGraphInput` source
    /// node that reads it, returning the producer handle for use inside the body.
    /// From outside, the parent wires this port (by name via `connect`).
    pub fn add_boundary_input<T: WithDataType + StaticPinKind>(
        &mut self,
        name: impl Into<String>,
    ) -> OutputPin<T> {
        let slot = self.inputs.len();
        self.inputs.push(InputPin::new_typed(name, T::DATA_TYPE));
        self.add_node(DtnGraphInput::<T>::new(slot))
    }

    /// The dynamically-typed counterpart of `add_boundary_input`, for ports whose
    /// data type is only known at runtime (e.g. ISF inputs). Takes an already-built
    /// pin so the caller decorates it with the `with_*` builder methods.
    pub fn add_boundary_input_dyn(
        &mut self,
        pin: InputPin<TypedAtConstruction>,
    ) -> OutputPin<TypedAtConstruction> {
        let slot = self.inputs.len();
        let data_type = pin.data_type();
        self.inputs.push(pin);
        self.add_node(DtnGraphInputDyn::new(slot, data_type))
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

/// **The whole compiler for one compilation unit**: expand `node` into a fresh
/// `IrGraph`, then codegen that into the executable desc. Run once for the root
/// and once per *gated* container body (a switcher scene, a frame-history
/// fallback, a `PerChannel` inner) - which is why `codegen` re-enters here.
/// The unit's own blackboard variables travel on the desc it returns (each
/// `DtnVariable` carries its declaration), so a gated unit declares variables
/// like any other.
/// See `135-Dtn Nodes and Compiler Phases.md` and `85-IrGraph and OpList.md`.
pub fn compile(node: Box<dyn ErasedDataNode>) -> Result<RtFunctionDesc> {
    codegen(&expand(node)?)
}

/// The **expand** phase on its own: `node` into a fresh `IrGraph`, its output
/// wired to the graph's. Callers that only want `compile` should use it instead;
/// this exists for tooling that inspects the graph between the phases (the test
/// runner's `--graph` dump).
pub fn expand(node: Box<dyn ErasedDataNode>) -> Result<IrGraph> {
    let mut graph = IrGraph::new();
    let outputs = node.expand_into_dyn(&mut graph)?;
    graph.set_output(outputs.output_pin()?);
    Ok(graph)
}

/// Verify a gated container's body against the signature the container needs:
/// its declared input pins are the unit's *parameters* (the container feeds one
/// per call, so they are legitimately unconnected - anything else unconnected is
/// a codegen error), and its outputs are what the container reads back.
pub fn verify_signature(
    node: &dyn DataNode,
    parameters: &[DataType],
    outputs: &[DataType],
) -> Result<()> {
    let actual_parameters: Vec<DataType> = node
        .input_pins()
        .iter()
        .map(|pin| pin.data_type())
        .collect();
    if actual_parameters != parameters {
        return Err(format!(
            "this container needs a body taking {parameters:?}, but the node it holds takes {actual_parameters:?}"
        )
        .into());
    }
    let actual_outputs: Vec<DataType> = node
        .output_pin_specs()
        .iter()
        .map(|spec| spec.data_type)
        .collect();
    if actual_outputs != outputs {
        return Err(format!(
            "this container needs a body returning {outputs:?}, but the node it holds returns {actual_outputs:?}"
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::{ColorValue, FloatValue};

    /// A container's declared signature is what separates a legitimate
    /// *parameter* (fed per call) from a wrong body: the parameter list and the
    /// output list must both match exactly.
    #[test]
    fn verify_signature_checks_parameters_and_outputs() {
        // A generator: no parameters, one Image out - a switcher scene or a
        // frame-history fallback.
        let mut generator = DataGraph::new();
        let size = generator.add_node(DtnRenderSize);
        let flat_color = {
            let mut flat_color = DtnFlatColorImage::new();
            flat_color
                .color
                .connect(generator.add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.))));
            flat_color.size.connect(size);
            generator.add_node(flat_color)
        };
        generator.set_output(flat_color);

        assert!(verify_signature(&generator, &[], &[DataType::Image]).is_ok());
        // Right outputs, but this container feeds a parameter the body doesn't take.
        assert!(verify_signature(&generator, &[DataType::Buffer], &[DataType::Image]).is_err());
        // Right parameters, wrong output type.
        assert!(verify_signature(&generator, &[], &[DataType::Buffer]).is_err());
    }

    /// A `DataGraph` child may only read a child added before it - a forward
    /// reference is a construction bug, not a silently-dropped edge.
    #[test]
    fn a_data_graph_child_cannot_read_a_later_node() {
        let mut graph = DataGraph::new();
        let mut flat_color = DtnFlatColorImage::new();
        // An address one past the end: no node lives there yet.
        flat_color
            .size
            .connect(OutputPin::<TypedAtConstruction>::new_typed(
                OutputPinAddress::new(NodeIndex(7)),
                DataType::ImageSize,
            ))
            .unwrap();
        graph.add_node(flat_color);

        let mut target = IrGraph::new();
        assert!(target.add_node(graph).is_err());
    }

    /// A graph output reports its producer's real data type - a Float-outputting
    /// subgraph must not pass for an Image (`try_typed` errs).
    #[test]
    fn graph_outputs_report_their_producers_data_type() {
        let mut graph = DataGraph::new();
        let constant = graph.add_node(DtnConstant::new(FloatValue(1.0)));
        graph.set_output(constant);

        assert_eq!(graph.output_pin_specs()[0].data_type, DataType::Float);

        let mut parent = IrGraph::new();
        let subgraph = parent.add_node(graph).unwrap();
        let output = subgraph.output_pin().unwrap();
        assert_eq!(output.data_type(), DataType::Float);
        assert!(output.try_typed::<DtyImage>().is_err());
        assert!(output.try_typed::<DtyFloat>().is_ok());
    }
}
