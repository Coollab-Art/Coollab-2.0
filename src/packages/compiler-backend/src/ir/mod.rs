//! The intermediate graph (`IrGraph`): the compiler's editable working form, a
//! single `Vec<IrNode>` of nodes - operations and sources alike, with no
//! distinction between them (that is `lower`'s job). Each node is a concrete
//! type implementing `IrNodeView`, holding its input pins as named, typed fields
//! (fixed-arity ops) or a typed `Vec` (the dynamic-arity `RenderPass` /
//! `Subgraph`); sources have no inputs and one typed output. Producers are
//! addressed by `IrPinRef` (a `NodeIndex`); `lower` turns the graph into a
//! runnable `OpSequenceDesc`. See `85-IrGraph and OpList.md`,
//! `87-Typed Operation Pins.md`, `91-IrNode Unification.md`, and
//! `92-IR Layer in Compiler.md` (why this lives in `compiler-backend`, one file per node).

mod ir_nodes;
mod lower;
mod pin;
mod ubo_layout;
pub use ir_nodes::*;
pub use lower::lower;
pub use pin::{ErasedValuePin, InputPinView, IrInputPin};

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
/// `OperationDesc`s, sources become the resolved-on-reference pool, `Subgraph`
/// is inlined away).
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
    Subgraph(IrnSubgraph),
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
            IrNode::Subgraph($node) => $body,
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

/// An input the graph expects its parent to feed (sub-graphs only). Editing
/// metadata read by the linker/editor; the runtime reads the `GraphInput`
/// source's `slot`, not this.
#[derive(Debug, Clone)]
pub struct InputPinDesc {
    pub label: String,
}

/// A node with exactly one statically-typed output, letting `graph.add_node(node)`
/// return a typed `OutputPin<DataType>` handle. Implemented by every node whose
/// output data type is statically known: all single-output operations, the
/// fixed-data-type sources (`RenderSize`/`CurrentDate`), and the typed source
/// builders (`IrnVariable<T>`, `IrnConstant<V>`, `IrnGraphInput<T>`), which erase
/// into their `*Source` payload via `T::DATA_TYPE`. Output-less sinks implement
/// `SinkNode` instead.
pub trait SingleOutputNode {
    type DataType;
    fn into_node(self) -> IrNode;
}

/// A node with no output (a side-effecting sink, e.g. `IrnFrameHistoryWrite`).
/// Added via `graph.add_sink_node(node)`, which returns no handle - a sink is never
/// referenced as a producer. See `104-Zero-Output IrNodes.md`.
pub trait SinkNode {
    fn into_node(self) -> IrNode;
}

macro_rules! impl_single_output_node {
    ($ty:ident => $data_type:ident, $variant:ident) => {
        impl SingleOutputNode for $ty {
            type DataType = dtype::$data_type;
            fn into_node(self) -> IrNode {
                IrNode::$variant(self)
            }
        }
    };
    (boxed $ty:ident => $data_type:ident, $variant:ident) => {
        impl SingleOutputNode for $ty {
            type DataType = dtype::$data_type;
            fn into_node(self) -> IrNode {
                IrNode::$variant(Box::new(self))
            }
        }
    };
}
impl_single_output_node!(boxed IrnRenderPass => Image, RenderPass);
impl_single_output_node!(IrnFrameHistoryRead => Image, FrameHistoryRead);
impl_single_output_node!(boxed IrnMakeShader => Shader, MakeShader);
impl_single_output_node!(boxed IrnMakeRenderPipeline => RenderPipeline, MakeRenderPipeline);
impl_single_output_node!(IrnFlatColor => Image, FlatColor);
impl_single_output_node!(IrnLoadImage => Image, LoadImage);
impl_single_output_node!(IrnUniformBuffer => UniformBuffer, UniformBuffer);
impl_single_output_node!(IrnRenderSizeExpression => ImageSize, RenderSizeExpression);
impl_single_output_node!(boxed IrnResizeImage => Image, ResizeImage);
impl_single_output_node!(IrnSwitcher => Image, Switcher);
impl_single_output_node!(IrnSubgraph => Image, Subgraph);
impl_single_output_node!(IrnAudioInput => MultiChannelBuffer, AudioInput);
impl_single_output_node!(IrnFft => Buffer, Fft);
impl_single_output_node!(IrnAudioVolume => Buffer, AudioVolume);
impl_single_output_node!(IrnPerChannel => MultiChannelBuffer, PerChannel);
impl_single_output_node!(IrnVideoPlayer => Image, VideoPlayer);
// Fixed-data-type sources: their output data type is intrinsic, so they need no builder.
impl_single_output_node!(IrnTime => Float, Time);
impl_single_output_node!(IrnRenderSize => ImageSize, RenderSize);
impl_single_output_node!(IrnCurrentDate => Date, CurrentDate);

impl SinkNode for IrnFrameHistoryWrite {
    fn into_node(self) -> IrNode {
        IrNode::FrameHistoryWrite(self)
    }
}

#[derive(Debug, Clone, Default)]
pub struct IrGraph {
    /// Every node - operations and sources alike, undistinguished (that is
    /// `lower`'s job). Addressed by `NodeIndex` / `IrPinRef`.
    pub nodes: Vec<IrNode>,
    /// The pin whose value is this graph's final result.
    pub output: Option<IrPinRef>,
    /// How many `FrameHistoryId`s this graph allocated (via `allocate_frame_history`).
    /// `lower` uses it to offset ids when this graph is inlined into a parent, the
    /// way it offsets nothing else - ids only need to be unique within one
    /// `OpSequence` (one ring store).
    frame_history_count: u64,
    pub variables: Vec<(VariableId, NamedVariable)>,
    /// The graph's external inputs (sub-graphs only), read by `GraphInput` nodes
    /// via their `slot`.
    pub signature_input_pins: Vec<InputPinDesc>,
}

impl IrGraph {
    /// Add a single-output node, returning a data-type-typed handle to its output
    /// that can be plugged into a same-data-type pin via `IrInputPin::connect`.
    /// Output-less sinks go through `add_sink_node` instead. Sources whose data type is
    /// value-dependent are built with `IrnVariable::<T>::new` / `IrnConstant::new`
    /// / `IrnGraphInput::<T>::new`. See `94-Typed Node Creation.md`.
    pub fn add_node<N: SingleOutputNode>(&mut self, node: N) -> OutputPin<N::DataType> {
        OutputPin::new(self.push_node(node.into_node()))
    }

    /// Add an output-less sink node (e.g. `IrnFrameHistoryWrite`). Returns no
    /// handle - a sink is never referenced as a producer; it runs by force-
    /// resolution regardless. See `94-Typed Node Creation.md`.
    pub fn add_sink_node<N: SinkNode>(&mut self, node: N) {
        self.push_node(node.into_node());
    }

    /// Push an already-erased node, returning a raw reference to its output.
    fn push_node(&mut self, node: IrNode) -> IrPinRef {
        let index = NodeIndex(self.nodes.len());
        self.nodes.push(node);
        IrPinRef::new(index)
    }

    /// Allocate a fresh `FrameHistoryId`, local to this graph; `lower` offsets it
    /// when the graph is inlined so ids stay unique within the resulting `OpSequence`.
    pub fn allocate_frame_history_id(&mut self) -> FrameHistoryId {
        let id = FrameHistoryId(self.frame_history_count);
        self.frame_history_count += 1;
        id
    }

    pub fn frame_history_count(&self) -> u64 {
        self.frame_history_count
    }

    /// Register a blackboard variable (distinct from adding an `IrnVariable<C>`
    /// node, which *reads* one).
    pub fn add_variable(&mut self, id: VariableId, desc: NamedVariable) {
        self.variables.push((id, desc));
    }

    /// Add a `Variable` source node reading `id`, typed dynamically. For callers
    /// that only know the data type at runtime (e.g. ISF inputs); prefer the typed
    /// `add_node(IrnVariable::<T>::new(id))` where `T` is statically known.
    pub fn add_variable_node(&mut self, id: VariableId, data_type: DataType) -> IrPinRef {
        self.push_node(IrNode::Variable(VariableSource { id, data_type }))
    }

    pub fn set_output(&mut self, output: impl Into<IrPinRef>) {
        self.output = Some(output.into());
    }

    /// Plug `source` into `consumer`'s input pin `pin_index` (sets the pin's
    /// `from`). For the dynamic-arity nodes whose pins are addressed by index
    /// (`Subgraph` image inputs, `RenderPass` bind-group entries); fixed-arity
    /// nodes are wired by setting their named field at construction.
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
