//! The intermediate graph (`IrGraph`): the compiler's editable working form, a
//! single `Vec<IrNode>` of nodes - operations and sources alike, with no
//! distinction between them (that is `codegen`'s job). Each node is a concrete
//! type implementing `DataNode`, holding its compile-time-known input pins in a
//! `#[derive(IrInputPins)]` `input_pins` sub-struct (fixed-arity ops) or a typed
//! `Vec` (the dynamic-arity `RenderPass`/`UniformBuffer`); a nested graph is itself
//! a node (`IrNode::Graph`, its pins the inner graph's boundary ports); sources
//! have no inputs and one typed output. `add_node` returns a handle to the added
//! node - `NodeRef<T>` for a single-output node, `NodeHandle` (explicit output
//! selection) for a multi-output node or graph, `()` for a sink; a producer is
//! always a typed `OutputPin` handle (the bare `OutputPinAddress` is only the
//! stored edge address); `codegen` turns a root node into a runnable
//! `RtFunctionDesc`. See `85-IrGraph and OpList.md`,
//! `92-IR Layer in Compiler.md` (why this lives in `compiler-backend`),
//! `105-Graph as Node and Ir Wrapper.md` (the `Ir`/`IrGraph`/boundary-port model),
//! `108-Pin-Model Overhaul.md` (the pin sub-structs + `NodeRef`), and
//! `125-Multi-Output Operations.md`.

mod bind_group_layout;
mod ir_nodes;
mod codegen;
mod pin;
mod ubo_layout;
pub use bind_group_layout::*;
pub use ir_nodes::*;
pub use codegen::codegen;
pub(crate) use pin::connected_pin;
pub use pin::{
    ConnectInto, InputPin, InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress,
    StaticPinKind, TypedAtConstruction,
};
pub use ubo_layout::*;

use runtime::operations::prelude::*;
use std::marker::PhantomData;
use utils::Result;
use variables::prelude::{NamedVariable, VariableId};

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

/// A node whose pins carry `Data` - the trait shared by every node, atomic
/// (`IrNode` delegates to the inner node) and composite alike.
/// Anything generic over nodes (the editor, the variables plugger) takes this
/// and treats both families alike: enumerate/wire pins without knowing the
/// concrete type. Named for the data-flow node family - the planned v1-style
/// nodes (semantic-typed pins, edges as expression composition) carry no `Data`
/// and will not implement it.
pub trait DataNode {
    fn label(&self) -> Option<&str>;
    fn input_pins(&self) -> Vec<&dyn InputPinView>;
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView>;
    fn output_pins(&self) -> Vec<OutputPinSpec>;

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
    FlatColor(DtnFlatColor),
    UninitializedDepth(DtnUninitializedDepth),
    UninitializedImage(DtnUninitializedImage),
    ColorAttachment(DtnColorAttachment),
    DepthStencilAttachment(DtnDepthStencilAttachment),
    LoadImage(DtnLoadImage),
    VertexBuffer(DtnVertexBuffer),
    VertexBufferLayout(DtnVertexBufferLayout),
    IndexBuffer(DtnIndexBuffer),
    UniformBuffer(DtnUniformBuffer),
    RenderSizeExpression(DtnRenderSizeExpression),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    ResizeImage(Box<DtnResizeImage>),
    ImageSize(DtnImageSize),
    MultiChannelBufferToImage(DtnMultiChannelBufferToImage),
    Convert(ConvertNode),
    ConvertTimeToFloat(DtnConvertTimeToFloat),
    Switcher(DtnSwitcher),
    // A nested graph used as a node (its pins are the inner graph's boundary
    // ports); inlined away by `codegen`.
    Graph(Box<IrGraph>),
    AudioInput(DtnAudioInput),
    Fft(DtnFft),
    AudioVolume(DtnAudioVolume),
    PerChannel(DtnPerChannel),
    VideoPlayer(DtnVideoPlayer),
    // Sources. The varying-data-type ones (Constant/Variable/GraphInput) store an
    // erased `*Source` payload; their typed `Dtn*<T>` builders feed `add_node`.
    Constant(ConstantSource),
    Variable(VariableSource),
    RenderSize(DtnRenderSize),
    CurrentDate(DtnCurrentDate),
    GraphInput(GraphInputSource),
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
            IrNode::FlatColor($node) => $body,
            IrNode::UninitializedDepth($node) => $body,
            IrNode::UninitializedImage($node) => $body,
            IrNode::ColorAttachment($node) => $body,
            IrNode::DepthStencilAttachment($node) => $body,
            IrNode::LoadImage($node) => $body,
            IrNode::VertexBuffer($node) => $body,
            IrNode::VertexBufferLayout($node) => $body,
            IrNode::IndexBuffer($node) => $body,
            IrNode::UniformBuffer($node) => $body,
            IrNode::RenderSizeExpression($node) => $body,
            IrNode::ResizeImage($node) => $body,
            IrNode::ImageSize($node) => $body,
            IrNode::MultiChannelBufferToImage($node) => $body,
            IrNode::Convert($node) => $body,
            IrNode::ConvertTimeToFloat($node) => $body,
            IrNode::Switcher($node) => $body,
            IrNode::Graph($node) => $body,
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
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        with_node!(self, node => node.output_pins())
    }
}

/// A node that can be added to an `IrGraph` via `graph.add_node`, producing the
/// handle to the added *node* (not its pin): `NodeRef<DataType>` for a
/// single-output node, `()` for an output-less sink (e.g. `DtnFrameHistoryWrite`),
/// or (later) a node-defined struct for a multi-output node. Read a single output
/// via `NodeRef::output_pin` or the implicit `OutputPin<T>` coercion at a `connect`
/// site. Implemented by every node whose output shape is statically known:
/// single-output operations, the fixed-data-type sources (`RenderSize`/`CurrentDate`),
/// the typed source builders (`DtnVariable<T>`, `DtnConstant<V>`, `DtnGraphInput<T>`),
/// and the output-less `DtnFrameHistoryWrite`. See `94-Typed Node Creation.md`,
/// `104-Zero-Output IrNodes.md`, and `108-Pin-Model Overhaul.md`.
pub trait IntoIrNode {
    type Outputs;
    fn into_node(self) -> IrNode;
    /// Build the handle to a node placed at `base` (its `NodeRef`, `()`, ...).
    /// `node` is the just-erased node, so a dynamically-typed handle
    /// (`NodeHandle`) can capture its output data type.
    fn make_outputs(base: NodeIndex, node: &IrNode) -> Self::Outputs;
}

/// For a single-output node: implements `IntoIrNode` (the typed `add_node` handle,
/// the `IrNode` enum variant, `make_outputs`) *and* the node's `output_pins`
/// descriptor, both from one output-type token - so the data type is declared once,
/// in the node's own file. `boxed` wraps the enum payload in a `Box`. Invoke it
/// next to the struct; a node whose output type isn't a single fixed token (`DtnConvertTo`,
/// `IrGraph`) hand-writes these instead. See `108-Pin-Model Overhaul.md`.
macro_rules! impl_ir_node {
    ($ty:ident => $data_type:ident, $variant:ident) => {
        impl_ir_node!(@impl $ty => $data_type, $variant, self => $crate::ir::IrNode::$variant(self));
    };
    (boxed $ty:ident => $data_type:ident, $variant:ident) => {
        impl_ir_node!(@impl $ty => $data_type, $variant, self => $crate::ir::IrNode::$variant(Box::new(self)));
    };
    (@impl $ty:ident => $data_type:ident, $variant:ident, $self:ident => $into:expr) => {
        pastey::paste! {
            impl $crate::ir::IntoIrNode for $ty {
                type Outputs = $crate::ir::NodeRef<[<Dty $data_type>]>;
                fn into_node($self) -> $crate::ir::IrNode {
                    $into
                }
                fn make_outputs(base: $crate::ir::NodeIndex, _node: &$crate::ir::IrNode) -> Self::Outputs {
                    $crate::ir::NodeRef::new(base)
                }
            }
            impl $ty {
                /// The node's single output pin descriptor (feeds `DataNode::output_pins`).
                pub(crate) fn output_pins_impl() -> Vec<$crate::ir::OutputPinSpec> {
                    vec![$crate::ir::OutputPinSpec::new("output", DataType::$data_type)]
                }
            }
        }
    };
}
pub(crate) use impl_ir_node;

/// A named graph output: which inner producer it reads, and that producer's
/// data type (captured by `set_output`/`add_output`, reported by `output_pins()`).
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
    /// The program-global registrations (blackboard variables, frame-history
    /// ids) accumulated while this graph is built - variables are an *output*
    /// of expansion. Owned by the graph so a composite's `expand_into` can
    /// register through the graph alone; `Ir::from_graph` collects them.
    ctx: IrConstructionCtx,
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
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        self.outputs
            .iter()
            .map(|output| OutputPinSpec::new(output.name.clone(), output.data_type))
            .collect()
    }
}

/// Typed handle to a just-added single-output node - the value `add_node` returns.
/// `add_node` hands back the *node*, not a pin: get its output pin with
/// `.output_pin()`, or rely on `ConnectInto` at a `connect` site / the
/// `IntoOutputPin` erasure at a producer-accepting API
/// (offered only for single-output nodes, where it's unambiguous). A future
/// multi-output node returns a node-defined struct instead. See
/// `108-Pin-Model Overhaul.md`.
#[derive(Debug, Clone, Copy)]
pub struct NodeRef<T> {
    node: NodeIndex,
    data_type: PhantomData<T>,
}

impl<T> NodeRef<T> {
    pub fn new(node: NodeIndex) -> Self {
        Self {
            node,
            data_type: PhantomData,
        }
    }
}

impl<T: StaticPinKind> NodeRef<T> {
    /// This node's output pin (the explicit form of the `OutputPin<T>` coercion).
    pub fn output_pin(self) -> OutputPin<T> {
        OutputPin::new(OutputPinAddress::new(self.node))
    }
}

impl<T: StaticPinKind> From<NodeRef<T>> for OutputPin<T> {
    fn from(handle: NodeRef<T>) -> Self {
        handle.output_pin()
    }
}

impl<T: StaticPinKind> IntoOutputPin for NodeRef<T> {
    fn into_output_pin(self) -> OutputPin<TypedAtConstruction> {
        self.output_pin().into_output_pin()
    }
}

/// A single-output node connects like its output pin (so
/// `pin.connect(graph.add_node(node))` needs no `.output_pin()`).
impl<T, K> ConnectInto<K> for NodeRef<T>
where
    T: StaticPinKind,
    K: PinKind,
    OutputPin<T>: ConnectInto<K>,
{
    type Output = <OutputPin<T> as ConnectInto<K>>::Output;
    fn connect_into(self, pin: &mut InputPin<K>) -> Self::Output {
        self.output_pin().connect_into(pin)
    }
}

/// Handle to a node whose output type isn't known at compile time - a nested
/// graph (`IrNode::Graph`) or a pre-erased `IrNode`, which may expose several
/// named outputs. Unlike a single-output `NodeRef`, it deliberately does NOT
/// implicitly coerce to a producer: pick an output explicitly - `output_pin()`
/// for a sole-output node, `output_pin_named(name)` when there are several - so
/// a multi-output node can never silently connect through its first port. Wire
/// the node's own inputs by name before nesting it (`IrNode::input_pin`).
/// See `122-NodeHandle No Implicit Coercion.md`.
#[derive(Debug, Clone)]
pub struct NodeHandle {
    node: NodeIndex,
    /// Every boundary output, in declaration order; a producer is selected from
    /// one of these by `output_pin`/`output_pin_named`.
    outputs: Vec<OutputPinSpec>,
}

impl NodeHandle {
    pub fn new(node: NodeIndex, added: &IrNode) -> Self {
        Self {
            node,
            outputs: added.output_pins(),
        }
    }

    /// The sole output as a runtime-typed producer. A node exposing several
    /// outputs must select one by name (`output_pin_named`); this errs unless
    /// there is exactly one.
    pub fn output_pin(&self) -> Result<OutputPin<TypedAtConstruction>> {
        match self.outputs.as_slice() {
            [_] => Ok(self.producer(0)),
            outputs => Err(format!(
                "output_pin() needs exactly one output but the node has {}; select one with output_pin_named",
                outputs.len()
            )
            .into()),
        }
    }

    /// A named output as a runtime-typed producer. Errs if no output has `name`.
    pub fn output_pin_named(&self, name: &str) -> Result<OutputPin<TypedAtConstruction>> {
        let Some(index) = self.outputs.iter().position(|output| output.name == name) else {
            return Err(format!("no output named '{name}'").into());
        };
        Ok(self.producer(index))
    }

    fn producer(&self, output: usize) -> OutputPin<TypedAtConstruction> {
        OutputPin::new_typed(
            OutputPinAddress {
                node: self.node,
                output,
            },
            self.outputs[output].data_type,
        )
    }
}

impl IntoIrNode for IrGraph {
    type Outputs = NodeHandle;
    fn into_node(self) -> IrNode {
        IrNode::Graph(Box::new(self))
    }
    fn make_outputs(base: NodeIndex, node: &IrNode) -> Self::Outputs {
        NodeHandle::new(base, node)
    }
}

/// A pre-erased node nests via `add_node` like any other; its output type is not
/// statically known, so the handle is the runtime-typed `NodeHandle`.
impl IntoIrNode for IrNode {
    type Outputs = NodeHandle;
    fn into_node(self) -> IrNode {
        self
    }
    fn make_outputs(base: NodeIndex, node: &IrNode) -> Self::Outputs {
        NodeHandle::new(base, node)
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

    /// Add a node, returning the handle to the added *node*: a `NodeRef<DataType>`
    /// for a single-output node, `()` for an output-less sink (e.g.
    /// `DtnFrameHistoryWrite`). A single-output `NodeRef` plugs straight into a
    /// same-data-type pin (`InputPin::connect` accepts it), or yields its
    /// `OutputPin<T>` via `.output_pin()`. Sources whose data type is
    /// value-dependent are built with `DtnVariable::<T>::new` /
    /// `DtnGraphInput::<T>::new`; for a constant use `add_node_constant` rather
    /// than spelling out `DtnConstant`. See `94-Typed Node Creation.md` and
    /// `108-Pin-Model Overhaul.md`.
    /// The graph's program-global registrations (blackboard variables,
    /// frame-history ids); construction code registers through this.
    pub fn ctx(&self) -> &IrConstructionCtx {
        &self.ctx
    }
    pub fn ctx_mut(&mut self) -> &mut IrConstructionCtx {
        &mut self.ctx
    }

    pub fn add_node<N: IntoIrNode>(&mut self, node: N) -> N::Outputs {
        let node = node.into_node();
        let index = NodeIndex(self.nodes.len());
        let outputs = N::make_outputs(index, &node);
        self.nodes.push(node);
        outputs
    }

    /// Add a constant-value source, returning its typed node handle. Sugar for
    /// `add_node(DtnConstant::new(value))` so `DtnConstant` is rarely spelled out.
    pub fn add_node_constant<V: TypedValue>(&mut self, value: V) -> NodeRef<V::DataType> {
        self.add_node(DtnConstant::new(value))
    }

    /// Add a `Variable` source node reading `id`, typed dynamically. For callers
    /// that only know the data type at runtime (e.g. ISF inputs); prefer the typed
    /// `add_node(DtnVariable::<T>::new(id))` where `T` is statically known.
    pub fn add_variable_node(
        &mut self,
        id: VariableId,
        data_type: DataType,
    ) -> OutputPin<TypedAtConstruction> {
        self.add_erased_source_node(
            IrNode::Variable(VariableSource { id, data_type }),
            data_type,
        )
    }

    /// Register a named, typed boundary input and add the `DtnGraphInput` source
    /// node that reads it, returning the producer handle for use inside the body.
    /// From outside, the parent wires this port (by name via `connect`).
    pub fn add_boundary_input<T: WithDataType>(&mut self, name: impl Into<String>) -> NodeRef<T> {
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
        self.add_erased_source_node(
            IrNode::GraphInput(GraphInputSource { slot, data_type }),
            data_type,
        )
    }

    /// Push a single-output source whose data type is only known at runtime,
    /// building its producer directly rather than through the multi-output-aware
    /// `NodeHandle`.
    fn add_erased_source_node(
        &mut self,
        node: IrNode,
        data_type: DataType,
    ) -> OutputPin<TypedAtConstruction> {
        let index = NodeIndex(self.nodes.len());
        self.nodes.push(node);
        OutputPin::new_typed(OutputPinAddress::new(index), data_type)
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

/// Build a self-contained subgraph node: a fresh `IrGraph` populated by
/// `build`, whose returned producer becomes the graph's output. The routine wrap
/// for storing appended-style construction (e.g. a composite node) into the
/// `IrNode` container fields (`DtnSwitcher.subgraphs`,
/// `DtnFrameHistoryRead.fallback`, `DtnPerChannel.inner`):
/// `subgraph(|graph| composite.expand_into(graph))?`.
pub fn subgraph<P: IntoOutputPin>(
    build: impl FnOnce(&mut IrGraph) -> Result<P>,
) -> Result<IrNode> {
    let mut graph = IrGraph::new();
    let output = build(&mut graph)?;
    graph.set_output(output);
    Ok(graph.into_node())
}

/// The top-level compiled unit the compiler produces and the runtime
/// instantiates: the root `IrNode` (any node - typically a `Graph`) plus the
/// global registries it needs (currently the blackboard variables it declares).
/// **Inert data** - compiling produces an `Ir` with no side effects; the
/// variables become active only when the runtime instantiates the `Ir` (seeding
/// the blackboard from `variables()`). Built via `IrConstructionCtx`. See
/// `105-Graph as Node and Ir Wrapper.md` and `107-Ir Holds a Node.md` (why the
/// root is any `IrNode`, not specifically an `IrGraph`).
#[derive(Debug, Clone)]
pub struct Ir {
    pub node: IrNode,
    variables: Vec<(VariableId, NamedVariable)>,
}

impl Ir {
    /// A node that declares no blackboard variables (e.g. a hand-built test
    /// graph or a pure generator). For nodes that register variables, build
    /// through `IrConstructionCtx` and call `finish`.
    pub fn from_node(node: impl IntoIrNode) -> Self {
        Self {
            node: node.into_node(),
            variables: Vec::new(),
        }
    }

    /// Assemble the `Ir` from a root graph, collecting the variables its
    /// construction registered (through `IrGraph::ctx_mut`).
    pub fn from_graph(mut graph: IrGraph) -> Self {
        let ctx = std::mem::take(&mut graph.ctx);
        ctx.finish(graph)
    }

    /// The blackboard variables this graph declares; the runtime seeds the
    /// blackboard from these at instantiation.
    pub fn variables(&self) -> &[(VariableId, NamedVariable)] {
        &self.variables
    }
}

/// The narrow facade construction code uses to register the program-global
/// resources of the `Ir` being built (currently just blackboard variables).
/// Deliberately does not expose the `Ir` itself, so compilation cannot activate
/// anything - it only accumulates declarations, assembled into an `Ir` by
/// `finish`. See `105-Graph as Node and Ir Wrapper.md`.
#[derive(Debug, Clone, Default)]
pub struct IrConstructionCtx {
    variables: Vec<(VariableId, NamedVariable)>,
    frame_history_count: u64,
}

impl IrConstructionCtx {
    /// Register a blackboard variable (distinct from adding an `DtnVariable<T>`
    /// node, which *reads* one).
    pub fn register_variable(&mut self, id: VariableId, desc: NamedVariable) {
        self.variables.push((id, desc));
    }

    /// Allocate a fresh `FrameHistoryId`, unique across everything built with this
    /// ctx (program-global). Because a single `RtFunction` is generated from one
    /// ctx, ids are unique within it by construction - no per-inline offset. See
    /// the IR construction redesign plan.
    pub fn allocate_frame_history_id(&mut self) -> FrameHistoryId {
        let id = FrameHistoryId(self.frame_history_count);
        self.frame_history_count += 1;
        id
    }

    /// The variables registered so far - for construction-time lookups (e.g.
    /// resolving a render-size expression variable's data type).
    pub fn variables(&self) -> &[(VariableId, NamedVariable)] {
        &self.variables
    }

    /// Assemble the finished `Ir` from the built root node and the registered
    /// globals.
    pub fn finish(self, node: impl IntoIrNode) -> Ir {
        Ir {
            node: node.into_node(),
            variables: self.variables,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::FloatValue;

    /// A graph output reports its producer's real data type - a Float-outputting
    /// subgraph must not pass for an Image (`try_typed` errs).
    #[test]
    fn graph_outputs_report_their_producers_data_type() {
        let mut graph = IrGraph::new();
        let constant = graph.add_node_constant(FloatValue(1.0));
        graph.set_output(constant);

        assert_eq!(graph.output_pins()[0].data_type, DataType::Float);

        let mut parent = IrGraph::new();
        let subgraph = parent.add_node(graph);
        let output = subgraph.output_pin().unwrap();
        assert_eq!(output.data_type(), DataType::Float);
        assert!(output.try_typed::<DtyImage>().is_err());
        assert!(output.try_typed::<DtyFloat>().is_ok());
    }
}
