//! The intermediate graph (`IrnGraph`): the compiler's editable working form, a
//! single `Vec<IrNode>` of nodes - operations and sources alike, with no
//! distinction between them (that is `lower`'s job). Each node is a concrete
//! type implementing `IrNodeView`, holding its input pins as named, typed fields
//! (fixed-arity ops) or a typed `Vec` (the dynamic-arity `RenderPass`); a nested
//! graph is itself a node (`IrNode::Graph`, its pins the inner graph's boundary
//! ports); sources have no inputs and one typed output. Producers are
//! addressed by `IrPinRef` (a `NodeIndex`); `lower` turns the graph into a
//! runnable `OpSequenceDesc`. See `85-IrGraph and OpList.md`,
//! `92-IR Layer in Compiler.md` (why this lives in `compiler-backend`), and
//! `105-Graph as Node and Ir Wrapper.md` (the `Ir`/`IrnGraph`/boundary-port model).

mod ir_nodes;
mod lower;
mod pin;
mod ubo_layout;
pub use ir_nodes::*;
pub use lower::lower;
pub use pin::{BoundaryPort, ErasedValuePin, InputPinView, IrInputPin};

use runtime::operations::prelude::*;
use variables::prelude::{NamedVariable, VariableId};

/// A producer's output, for the editor to enumerate. Operations are
/// single-output today; the data type lets the UI color/validate the pin.
#[derive(Debug, Clone)]
pub struct IrOutputPin {
    pub name: String,
    pub data_type: DataType,
}

impl IrOutputPin {
    pub fn new(name: impl Into<String>, data_type: DataType) -> Self {
        Self {
            name: name.into(),
            data_type,
        }
    }
}

/// Uniform view over any IR node - operation or source. Each concrete node type
/// implements it (so the editor can enumerate/wire pins without knowing the
/// type); `IrNode` delegates to the inner node.
pub trait IrNodeView {
    fn label(&self) -> Option<&str>;
    fn input_pins(&self) -> Vec<&dyn InputPinView>;
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView>;
    fn output_pins(&self) -> Vec<IrOutputPin>;
}

/// A single-output image node (the common case): no-arg helper for the impls in
/// the `ir_nodes` files.
pub(crate) fn image_output() -> Vec<IrOutputPin> {
    vec![IrOutputPin::new("output", DataType::Image)]
}

/// Generates `input_pins` + `input_pins_mut` for an `IrNodeView` impl from a
/// single pin declaration, so the shared/mut pair isn't written twice. Forms:
/// a list of named pin fields (zero or more), or `spread <field>` for a `Vec`
/// of pins (dynamic-arity nodes). `RenderPass` and `RenderSizeExpression` write
/// both by hand - their pins come from nested structures.
macro_rules! ir_input_pins {
    ($($field:ident),* $(,)?) => {
        fn input_pins(&self) -> Vec<&dyn $crate::ir::InputPinView> {
            vec![$(&self.$field as &dyn $crate::ir::InputPinView),*]
        }
        fn input_pins_mut(&mut self) -> Vec<&mut dyn $crate::ir::InputPinView> {
            vec![$(&mut self.$field as &mut dyn $crate::ir::InputPinView),*]
        }
    };
    (spread $field:ident) => {
        fn input_pins(&self) -> Vec<&dyn $crate::ir::InputPinView> {
            self.$field.iter().map(|pin| pin as &dyn $crate::ir::InputPinView).collect()
        }
        fn input_pins_mut(&mut self) -> Vec<&mut dyn $crate::ir::InputPinView> {
            self.$field.iter_mut().map(|pin| pin as &mut dyn $crate::ir::InputPinView).collect()
        }
    };
}
pub(crate) use ir_input_pins;

/// Every node in the editable IR - operations and sources alike, with no
/// distinction between them (that is `lower`'s job: operations become ordered
/// `OperationDesc`s, sources become the resolved-on-reference pool, a nested
/// `Graph` is inlined away).
#[derive(Debug, Clone)]
pub enum IrNode {
    // Operations.
    RenderPass(Box<IrnRenderPass>),
    FrameHistoryRead(IrnFrameHistoryRead),
    FrameHistoryWrite(IrnFrameHistoryWrite),
    // Boxed: their fat IR pins make them much larger than the other variants.
    MakeShader(Box<IrnMakeShader>),
    MakeRenderPipeline(Box<IrnMakeRenderPipeline>),
    FlatColor(IrnFlatColor),
    LoadImage(IrnLoadImage),
    UniformBuffer(IrnUniformBuffer),
    RenderSizeExpression(IrnRenderSizeExpression),
    // Boxed: 3 fat IR pins make it much larger than the other variants.
    ResizeImage(Box<IrnResizeImage>),
    Convert(ConvertNode),
    Switcher(IrnSwitcher),
    // A nested graph used as a node (its pins are the inner graph's boundary
    // ports); inlined away by `lower`.
    Graph(Box<IrnGraph>),
    AudioInput(IrnAudioInput),
    Fft(IrnFft),
    AudioVolume(IrnAudioVolume),
    PerChannel(IrnPerChannel),
    VideoPlayer(IrnVideoPlayer),
    // Sources. The varying-data-type ones (Constant/Variable/GraphInput) store an
    // erased `*Source` payload; their typed `Irn*<T>` builders feed `add_node`.
    Constant(ConstantSource),
    Variable(VariableSource),
    Time(IrnTime),
    RenderSize(IrnRenderSize),
    CurrentDate(IrnCurrentDate),
    GraphInput(GraphInputSource),
}

/// Run `$body` against the inner concrete node of any `IrNode` variant.
macro_rules! with_node {
    ($self:expr, $node:ident => $body:expr) => {
        match $self {
            IrNode::RenderPass($node) => $body,
            IrNode::FrameHistoryRead($node) => $body,
            IrNode::FrameHistoryWrite($node) => $body,
            IrNode::MakeShader($node) => $body,
            IrNode::MakeRenderPipeline($node) => $body,
            IrNode::FlatColor($node) => $body,
            IrNode::LoadImage($node) => $body,
            IrNode::UniformBuffer($node) => $body,
            IrNode::RenderSizeExpression($node) => $body,
            IrNode::ResizeImage($node) => $body,
            IrNode::Convert($node) => $body,
            IrNode::Switcher($node) => $body,
            IrNode::Graph($node) => $body,
            IrNode::AudioInput($node) => $body,
            IrNode::Fft($node) => $body,
            IrNode::AudioVolume($node) => $body,
            IrNode::PerChannel($node) => $body,
            IrNode::VideoPlayer($node) => $body,
            IrNode::Constant($node) => $body,
            IrNode::Variable($node) => $body,
            IrNode::Time($node) => $body,
            IrNode::RenderSize($node) => $body,
            IrNode::CurrentDate($node) => $body,
            IrNode::GraphInput($node) => $body,
        }
    };
}

impl IrNodeView for IrNode {
    fn label(&self) -> Option<&str> {
        with_node!(self, node => node.label())
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        with_node!(self, node => node.input_pins())
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        with_node!(self, node => node.input_pins_mut())
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        with_node!(self, node => node.output_pins())
    }
}

/// A node that can be added to an `IrnGraph` via `graph.add_node`, producing the
/// typed handle to its output(s): `OutputPin<DataType>` for a single-output node,
/// `()` for an output-less sink (e.g. `IrnFrameHistoryWrite`), or (later) a
/// node-defined struct of typed handles for a multi-output node. Implemented by
/// every node whose output shape is statically known: single-output operations,
/// the fixed-data-type sources (`RenderSize`/`CurrentDate`), the typed source
/// builders (`IrnVariable<T>`, `IrnConstant<V>`, `IrnGraphInput<T>`), and the
/// output-less `IrnFrameHistoryWrite`. See `94-Typed Node Creation.md` and
/// `104-Zero-Output IrNodes.md`.
pub trait IntoIrNode {
    type Outputs;
    fn into_node(self) -> IrNode;
    /// Build the typed output handle(s) for a node placed at `base`.
    fn make_outputs(base: NodeIndex) -> Self::Outputs;
}

macro_rules! impl_into_ir_node {
    ($ty:ident => $data_type:ident, $variant:ident) => {
        impl IntoIrNode for $ty {
            type Outputs = OutputPin<dtype::$data_type>;
            fn into_node(self) -> IrNode {
                IrNode::$variant(self)
            }
            fn make_outputs(base: NodeIndex) -> Self::Outputs {
                OutputPin::new(IrPinRef::new(base))
            }
        }
    };
    (boxed $ty:ident => $data_type:ident, $variant:ident) => {
        impl IntoIrNode for $ty {
            type Outputs = OutputPin<dtype::$data_type>;
            fn into_node(self) -> IrNode {
                IrNode::$variant(Box::new(self))
            }
            fn make_outputs(base: NodeIndex) -> Self::Outputs {
                OutputPin::new(IrPinRef::new(base))
            }
        }
    };
}
impl_into_ir_node!(boxed IrnRenderPass => Image, RenderPass);
impl_into_ir_node!(IrnFrameHistoryRead => Image, FrameHistoryRead);
impl_into_ir_node!(boxed IrnMakeShader => Shader, MakeShader);
impl_into_ir_node!(boxed IrnMakeRenderPipeline => RenderPipeline, MakeRenderPipeline);
impl_into_ir_node!(IrnFlatColor => Image, FlatColor);
impl_into_ir_node!(IrnLoadImage => Image, LoadImage);
impl_into_ir_node!(IrnUniformBuffer => UniformBuffer, UniformBuffer);
impl_into_ir_node!(IrnRenderSizeExpression => ImageSize, RenderSizeExpression);
impl_into_ir_node!(boxed IrnResizeImage => Image, ResizeImage);
impl_into_ir_node!(IrnSwitcher => Image, Switcher);
impl_into_ir_node!(IrnAudioInput => MultiChannelBuffer, AudioInput);
impl_into_ir_node!(IrnFft => Buffer, Fft);
impl_into_ir_node!(IrnAudioVolume => Buffer, AudioVolume);
impl_into_ir_node!(IrnPerChannel => MultiChannelBuffer, PerChannel);
impl_into_ir_node!(IrnVideoPlayer => Image, VideoPlayer);
// Fixed-data-type sources: their output data type is intrinsic, so they need no builder.
impl_into_ir_node!(IrnTime => Float, Time);
impl_into_ir_node!(IrnRenderSize => ImageSize, RenderSize);
impl_into_ir_node!(IrnCurrentDate => Date, CurrentDate);

// An output-less sink: `add_node` returns `()`.
impl IntoIrNode for IrnFrameHistoryWrite {
    type Outputs = ();
    fn into_node(self) -> IrNode {
        IrNode::FrameHistoryWrite(self)
    }
    fn make_outputs(_base: NodeIndex) -> Self::Outputs {}
}

#[derive(Debug, Clone, Default)]
pub struct IrnGraph {
    /// Every node - operations and sources alike, undistinguished (that is
    /// `lower`'s job). Addressed by `NodeIndex` / `IrPinRef`.
    pub nodes: Vec<IrNode>,
    /// Named outputs (producer pin per name). When this graph is used as a node
    /// (`IrNode::Graph`), these are its output pins; the top-level graph presents
    /// them as the program outputs (the runtime uses the first as primary).
    pub outputs: Vec<(String, IrPinRef)>,
    /// Named, typed boundary inputs the parent feeds when this graph is used as a
    /// node. `IrnGraphInput` nodes inside the body read them by index; each port's
    /// `from` (set by the parent) is the external producer.
    pub inputs: Vec<BoundaryPort>,
}

impl IrNodeView for IrnGraph {
    fn label(&self) -> Option<&str> {
        None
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
    fn output_pins(&self) -> Vec<IrOutputPin> {
        // Graph outputs are images today; the name is the port name.
        self.outputs
            .iter()
            .map(|(name, _)| IrOutputPin::new(name.clone(), DataType::Image))
            .collect()
    }
}

/// Handle to a graph added as a node (`IrNode::Graph`). Wire its inputs by name
/// via `IrnGraph::connect`; use it as a producer (its first output) via
/// `Into<IrPinRef>`.
#[derive(Debug, Clone, Copy)]
pub struct SubgraphHandle {
    node: NodeIndex,
}

impl SubgraphHandle {
    pub fn new(node: NodeIndex) -> Self {
        Self { node }
    }
}

impl From<SubgraphHandle> for IrPinRef {
    fn from(handle: SubgraphHandle) -> Self {
        IrPinRef::new(handle.node)
    }
}

impl IntoIrNode for IrnGraph {
    type Outputs = SubgraphHandle;
    fn into_node(self) -> IrNode {
        IrNode::Graph(Box::new(self))
    }
    fn make_outputs(base: NodeIndex) -> Self::Outputs {
        SubgraphHandle::new(base)
    }
}

impl IrnGraph {
    /// Add a node, returning the typed handle to its output(s): an
    /// `OutputPin<DataType>` for a single-output node, `()` for an output-less
    /// sink (e.g. `IrnFrameHistoryWrite`). A single-output handle plugs into a
    /// same-data-type pin via `IrInputPin::connect`. Sources whose data type is
    /// value-dependent are built with `IrnVariable::<T>::new` / `IrnConstant::new`
    /// / `IrnGraphInput::<T>::new`. See `94-Typed Node Creation.md`.
    pub fn add_node<N: IntoIrNode>(&mut self, node: N) -> N::Outputs {
        let pin = self.push_node(node.into_node());
        N::make_outputs(pin.node)
    }

    /// Add a constant-value source, returning its typed output handle. Sugar for
    /// `add_node(IrnConstant::new(value))` so `IrnConstant` is rarely spelled out.
    pub fn add_node_constant<V: TypedValue>(&mut self, value: V) -> OutputPin<V::DataType> {
        self.add_node(IrnConstant::new(value))
    }

    /// Push an already-erased node, returning a raw reference to its output.
    fn push_node(&mut self, node: IrNode) -> IrPinRef {
        let index = NodeIndex(self.nodes.len());
        self.nodes.push(node);
        IrPinRef::new(index)
    }

    /// Add a `Variable` source node reading `id`, typed dynamically. For callers
    /// that only know the data type at runtime (e.g. ISF inputs); prefer the typed
    /// `add_node(IrnVariable::<T>::new(id))` where `T` is statically known.
    pub fn add_variable_node(&mut self, id: VariableId, data_type: DataType) -> IrPinRef {
        self.push_node(IrNode::Variable(VariableSource { id, data_type }))
    }

    /// Register a named, typed boundary input and add the `IrnGraphInput` source
    /// node that reads it, returning the producer handle for use inside the body.
    /// From outside, the parent wires this port (by name via `connect`).
    pub fn add_boundary_input<T: WithDataType>(&mut self, name: impl Into<String>) -> OutputPin<T> {
        let slot = self.inputs.len();
        self.inputs.push(BoundaryPort::new(name, T::DATA_TYPE));
        self.add_node(IrnGraphInput::<T>::new(slot))
    }

    /// The graph's primary output producer (first named output), if any.
    pub fn output(&self) -> Option<IrPinRef> {
        self.outputs.first().map(|(_, pin)| *pin)
    }

    /// Set the single (primary) output, named `"output"`. For a graph with
    /// several named outputs, use `add_output`.
    pub fn set_output(&mut self, output: impl Into<IrPinRef>) {
        self.outputs = vec![("output".to_owned(), output.into())];
    }

    /// Add a named output producer (for a graph exposing several outputs).
    pub fn add_output(&mut self, name: impl Into<String>, output: impl Into<IrPinRef>) {
        self.outputs.push((name.into(), output.into()));
    }

    /// Connect `source` into the named input pin of `consumer` (a graph node's
    /// boundary port, or any node with a named input pin). The graph-level, by-name
    /// counterpart of `IrInputPin::connect` - the pin is found and its data type
    /// checked at runtime (a graph node's ports are dynamic), unlike a fixed-arity
    /// node's typed field. Prefer this in authoring code over positional `wire`.
    pub fn connect(
        &mut self,
        consumer: impl Into<IrPinRef>,
        pin_name: &str,
        source: impl Into<IrPinRef>,
    ) {
        let consumer = consumer.into();
        let Some(node) = self.nodes.get_mut(consumer.node.0) else {
            debug_assert!(false, "connect: no node {:?}", consumer.node);
            return;
        };
        let mut pins = node.input_pins_mut();
        if let Some(pin) = pins.iter_mut().find(|pin| pin.name() == pin_name) {
            pin.set_from(Some(source.into()));
        } else {
            debug_assert!(
                false,
                "connect: no pin named '{pin_name}' on node {:?}",
                consumer.node
            );
        }
    }

    /// Plug `source` into `consumer`'s input pin `pin_index` (sets the pin's
    /// `from`). For dynamic-arity pins addressed by index (a graph node's boundary
    /// ports, `RenderPass` bind-group entries); prefer `connect` (by name) in
    /// authoring code. Fixed-arity nodes are wired by their named field.
    pub fn wire(
        &mut self,
        consumer: impl Into<IrPinRef>,
        pin_index: usize,
        source: impl Into<IrPinRef>,
    ) {
        let consumer = consumer.into();
        let Some(node) = self.nodes.get_mut(consumer.node.0) else {
            debug_assert!(false, "wire: no node {:?}", consumer.node);
            return;
        };
        let mut pins = node.input_pins_mut();
        if let Some(pin) = pins.get_mut(pin_index) {
            pin.set_from(Some(source.into()));
        } else {
            debug_assert!(
                false,
                "wire: no pin {pin_index} on node {:?}",
                consumer.node
            );
        }
    }
}

/// The top-level compiled unit the compiler produces and the runtime
/// instantiates: the root `IrnGraph` plus the global registries it needs
/// (currently the blackboard variables it declares). **Inert data** - compiling
/// produces an `Ir` with no side effects; the variables become active only when
/// the runtime instantiates the `Ir` (seeding the blackboard from `variables()`).
/// Built via `IrConstructionCtx`. See `105-Graph as Node and Ir Wrapper.md`.
#[derive(Debug, Clone, Default)]
pub struct Ir {
    pub graph: IrnGraph,
    variables: Vec<(VariableId, NamedVariable)>,
}

impl Ir {
    /// A graph that declares no blackboard variables (e.g. a hand-built test
    /// graph or a pure generator). For graphs that register variables, build
    /// through `IrConstructionCtx` and call `finish`.
    pub fn from_graph(graph: IrnGraph) -> Self {
        Self {
            graph,
            variables: Vec::new(),
        }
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
    /// Register a blackboard variable (distinct from adding an `IrnVariable<T>`
    /// node, which *reads* one).
    pub fn register_variable(&mut self, id: VariableId, desc: NamedVariable) {
        self.variables.push((id, desc));
    }

    /// Allocate a fresh `FrameHistoryId`, unique across everything built with this
    /// ctx (program-global). Because a single `OpSequence` is lowered from one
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

    /// Assemble the finished `Ir` from the built root graph and the registered
    /// globals.
    pub fn finish(self, graph: IrnGraph) -> Ir {
        Ir {
            graph,
            variables: self.variables,
        }
    }
}
