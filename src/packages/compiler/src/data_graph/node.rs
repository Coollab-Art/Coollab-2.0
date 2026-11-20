//! The `DataNode` trait family: the pin surface every DataNode exposes, the one
//! `expand_into` each DataNode writes, and the erasure machinery behind them.

use crate::data_graph::DataGraph;
use crate::ir::IrGraph;
use crate::pin::{
    InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress, OutputPinSpec, OutputPins,
    PinConnector, StaticPinKind, TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, PinKind};
use utils::{Result, list_by_similarity, user_error};

/// Derives everything a DataNode needs beyond its own `expand_into`: this trait's
/// whole impl, plus the pin constructors. Re-exported here so `use data_graph::DataNode`
/// brings in the trait and its derive together (they live in separate namespaces),
/// and `ir_derive` stays an implementation detail of this crate.
pub use ir_derive::DataNode;

/// A DataNode: its pins carry `Data`. The trait shared by every DataNode, atomic
/// (`IrNode` delegates to the inner DataNode) and composite alike.
/// Anything generic over DataNodes (the editor, the variables plugger) takes this
/// and treats both families alike: enumerate/wire pins without knowing the
/// concrete type. Named for the data-flow node family - the planned v1-style
/// nodes (semantic-typed pins, edges as expression composition) carry no `Data`
/// and will not implement it.
/// `Send`: a graph is handed to a compile task on another thread. `Sync`: a
/// shared DataNode (a state's initial value, held in an `Arc`) is sent with it.
pub trait DataNode: std::fmt::Debug + Send + Sync {
    fn label(&self) -> Option<&str>;
    /// Names this particular instance. A DataNode placed twice needs two labels:
    /// the label is the variable-ID scope the pluggers derive, so two DataNodes
    /// sharing one produce colliding variable IDs. No-op for a DataNode with no
    /// `label` field - one that carries no identity of its own, and so cannot
    /// be told apart from another of its kind anyway.
    fn set_label(&mut self, label: String);
    fn input_pins(&self) -> Vec<&dyn InputPinView>;
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView>;
    fn output_pin_specs(&self) -> Vec<OutputPinSpec>;

    fn input_pin(&mut self, name: &str) -> Result<PinConnector<'_>> {
        // Collected up front so the error can list them: `input_pins_mut`
        // borrows `self` mutably, so the names can't be gathered afterwards.
        let names: Vec<String> = self
            .input_pins()
            .iter()
            .map(|pin| pin.name().to_owned())
            .collect();
        let pin = self
            .input_pins_mut()
            .into_iter()
            .find(|pin| pin.name() == name);
        match pin {
            Some(pin) => Ok(PinConnector { pin }),
            None => Err(user_error!(
                "no input pin named '{name}'. This node has: {}",
                list_by_similarity(name, names.iter().map(String::as_str))
            )),
        }
    }
}

/// **The one insertion method every DataNode writes.** Expanding a DataNode means
/// putting it into a graph: an atomic pushes its single `IrNode`, a composite
/// appends the many IrNodes it stands for. `Outputs` is what the caller gets back,
/// per DataNode: `OutputPin<T>` for a single statically-typed output, `()` for a
/// sink (`DtnStateWrite`), `OutputPins` when the output *set* is only
/// known at build time (a render pass, a graph), and `Result<..>` for a
/// composite, whose expansion can fail. Keeping it an associated type is what
/// makes `pin.connect(graph.add_node(node))` a *compile*-time type check.
/// See `135-Dtn Nodes and Compiler Phases.md`, `94-Typed Node Creation.md`,
/// `104-Zero-Output IrNodes.md`, `108-Pin-Model Overhaul.md`, and
/// `117-Typed Producers.md`.
pub trait TypedDataNode: DataNode {
    type Outputs;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs;
}

/// The object-safe erased form of `TypedDataNode`, letting a container hold a
/// `Box<dyn ErasedDataNode>` of any DataNode. **Nobody implements this by
/// hand** - the blanket impl below derives it from the one `expand_into` a
/// DataNode writes.
/// It cannot be merged into `TypedDataNode`, whose associated `Outputs` would
/// have to be specified to name a `dyn` of it - see
/// `135-Dtn Nodes and Compiler Phases.md`.
pub trait ErasedDataNode: DataNode {
    fn expand_into_dyn(self: Box<Self>, graph: &mut IrGraph) -> Result<OutputPins>;
    /// `IrNode`/`IrGraph` and `DataGraph` all want `Clone`, and a
    /// `Box<dyn ErasedDataNode>` field breaks the derive - hence this (and the
    /// `Debug` supertrait on `DataNode`). The alternative, `Arc`, would give up
    /// mutation. Provided by the blanket impl; no DataNode writes it.
    fn clone_box(&self) -> Box<dyn ErasedDataNode>;
    fn as_any(&self) -> &dyn std::any::Any;
}

impl<N> ErasedDataNode for N
where
    N: TypedDataNode + Clone + 'static,
    N::Outputs: ErasedOutputs,
{
    fn expand_into_dyn(self: Box<Self>, graph: &mut IrGraph) -> Result<OutputPins> {
        graph.add_node(*self).erase()
    }
    fn clone_box(&self) -> Box<dyn ErasedDataNode> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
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
    fn set_label(&mut self, label: String) {
        (**self).set_label(label);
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

/// Erases any `TypedDataNode::Outputs` shape into the universal named producer
/// set. Implemented once per *shape*, never per DataNode.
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

/// A sink DataNode produces nothing.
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

/// A DataNode's outputs when the output *set* is fixed at compile time: a struct of
/// named `OutputPin<Dty*>` fields, so a consumer writes `outputs.view_proj`
/// instead of `output_pin_named("view_proj")?.try_typed()?`. `descriptors()` is
/// an associated fn because `output_pin_specs()` must answer *before* expansion,
/// when no `Outputs` value exists yet.
///
/// **Never implemented by hand** - `#[derive(StaticOutputs)]` derives it from the
/// fields, along with `ErasedOutputs` and `AddressedOutputs`, so a name, a data
/// type and an output slot are each declared exactly once (the field's
/// identifier, its type, its position). That is what makes "one producer per
/// declared output" structural rather than a convention. A DataNode then reaches
/// these through `impl_ir_node!`'s multi-output form. (A blanket impl from this
/// trait is out of reach: it would overlap `ErasedOutputs`' per-shape impls.)
/// See `142-Typed Multi-Output Nodes.md`.
pub trait StaticOutputs: ErasedOutputs + Sized {
    fn descriptors() -> Vec<OutputPinSpec>;
    fn at_node(node: NodeIndex) -> Self;
}

/// Re-exported beside the trait so `use data_graph::StaticOutputs` brings in both
/// (they live in separate namespaces), as with `DataNode` above.
pub use ir_derive::StaticOutputs;

/// The DataNode-insertion surface `IrGraph` and `DataGraph` share: adding a DataNode
/// whose output is a single pin - all a helper that only builds atomics needs. Lets one such helper serve both a composite's `expand_into`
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

    /// `add_node` for a DataNode whose single output's type is known at
    /// runtime only (`DynOutputNode`).
    fn add_dyn_node<N>(&mut self, node: N) -> OutputPin<TypedAtConstruction>
    where
        N: TypedDataNode<Outputs = OutputPin<TypedAtConstruction>>
            + DynOutputNode
            + Clone
            + 'static;
}

impl GraphBuilder for IrGraph {
    fn add_node<N, K>(&mut self, node: N) -> OutputPin<K>
    where
        N: TypedDataNode<Outputs = OutputPin<K>> + Clone + 'static,
        K: StaticPinKind,
    {
        IrGraph::add_node(self, node)
    }

    fn add_dyn_node<N>(&mut self, node: N) -> OutputPin<TypedAtConstruction>
    where
        N: TypedDataNode<Outputs = OutputPin<TypedAtConstruction>>
            + DynOutputNode
            + Clone
            + 'static,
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

    fn add_dyn_node<N>(&mut self, node: N) -> OutputPin<TypedAtConstruction>
    where
        N: TypedDataNode<Outputs = OutputPin<TypedAtConstruction>>
            + DynOutputNode
            + Clone
            + 'static,
    {
        DataGraph::add_node(self, node)
    }
}

/// A DataNode with exactly one output whose data type is a runtime value rather
/// than a `Dty*` marker, so its producer is `TypedAtConstruction` and the *DataNode*
/// is the only thing that knows the type: e.g. the `Dtn*Dyn` sources, a match
/// on an option. See `139-Dynamically-Typed Source Nodes.md`.
pub trait DynOutputNode {
    fn data_type(&self) -> DataType;
}

/// Rebuilds a DataNode's `Outputs` shape from the address it was stored at, *before*
/// it expands - what a `DataGraph` hands back, since it keeps its children
/// unexpanded. Implemented once per shape, never per DataNode, mirroring
/// `ErasedOutputs`. `Result<..>` unwraps: nothing has expanded yet, so nothing
/// can have failed, and the caller shouldn't write an always-`Ok` `?`.
///
/// Parameterized by the DataNode so an impl can *ask* it for what only it knows -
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
impl<N: DynOutputNode> AddressedOutputs<N> for OutputPin<TypedAtConstruction> {
    type Handle = OutputPin<TypedAtConstruction>;
    fn at_address(index: NodeIndex, node: &N) -> Self::Handle {
        OutputPin::new_typed(OutputPinAddress::new(index), node.data_type())
    }
}

/// A sink DataNode produces nothing.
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
