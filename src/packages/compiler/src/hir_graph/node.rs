//! The `HirNode` trait family: the pin surface every HirNode exposes, the one
//! `expand_into` each HirNode writes, and the erasure machinery behind them.

use crate::Callee;
use crate::hir_graph::HirGraph;
use crate::ir::{IrGraph, StateSpec, StateSpecDyn};
use crate::pin::{
    InputPinGroup, InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress,
    OutputPinSpec, OutputPins, PinKind, PinType, StaticPinKind, TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, WithDataType};
use utils::Result;

/// Derives everything a HirNode needs beyond its own `expand_into`: this trait's
/// whole impl, plus the pin constructors. Re-exported here so `use hir_graph::HirNode`
/// brings in the trait and its derive together (they live in separate namespaces),
/// and `ir_derive` stays an implementation detail of this crate.
pub use ir_derive::HirNode;

/// A HirNode: its pins carry `Data`. The trait shared by every HirNode, atomic
/// (`IrNode` delegates to the inner HirNode) and composite alike.
/// Anything generic over HirNodes takes this and treats both families alike;
/// what only enumerates or wires input pins (the value pluggers) takes its
/// supertrait `InputPinGroup`, which pins no HirNode holds have too. Named
/// for the data-flow node family - the planned v1-style
/// nodes (semantic-typed pins, edges as expression composition) carry no `Data`
/// and will not implement it.
/// `Send`: a graph is handed to a compile task on another thread. `Sync`: a
/// shared HirNode (a state's seed, held in an `Arc`) is sent with it.
pub trait HirNode: InputPinGroup + std::fmt::Debug + Send + Sync {
    fn label(&self) -> Option<&str>;
    /// Names this particular instance, for display: what an error or a
    /// profile shows it as. No-op for a HirNode with no `label` field.
    fn set_label(&mut self, label: String);
    fn output_pin_specs(&self) -> Vec<OutputPinSpec>;
    /// The callees it calls, or the HirNodes it expands into call, made when it was built:
    /// `compile_unit` builds them all before expanding it, as a call a function crosses expands
    /// its callee's graph (`HirCall`'s crossing). Derived from its fields marked
    /// `#[hir_node(callees)]`.
    fn callees(&self) -> Vec<Callee>;
}

/// What holds callees a HirNode answers for ([`HirNode::callees`]), as a field
/// marked `#[hir_node(callees)]`.
pub trait HoldsCallees {
    fn add_callees(&self, callees: &mut Vec<Callee>);
}

impl HoldsCallees for Callee {
    fn add_callees(&self, callees: &mut Vec<Callee>) {
        callees.push(self.clone());
    }
}

/// The callees of a HirNode held to expand into.
impl<N: HirNode> HoldsCallees for N {
    fn add_callees(&self, callees: &mut Vec<Callee>) {
        callees.extend(self.callees());
    }
}

impl<T: HoldsCallees> HoldsCallees for Option<T> {
    fn add_callees(&self, callees: &mut Vec<Callee>) {
        if let Some(held) = self {
            held.add_callees(callees);
        }
    }
}

impl<T: HoldsCallees> HoldsCallees for Vec<T> {
    fn add_callees(&self, callees: &mut Vec<Callee>) {
        for held in self {
            held.add_callees(callees);
        }
    }
}

impl<T: WithDataType> HoldsCallees for StateSpec<T> {
    fn add_callees(&self, callees: &mut Vec<Callee>) {
        callees.push(self.seed.clone());
    }
}

impl HoldsCallees for StateSpecDyn {
    fn add_callees(&self, callees: &mut Vec<Callee>) {
        callees.push(self.seed.clone());
    }
}

/// **The one insertion method every HirNode writes.** Expanding a HirNode means
/// putting it into a graph: an atomic pushes its single `IrNode`, a composite
/// appends the many IrNodes it stands for. `Outputs` is what the caller gets back,
/// per HirNode: `OutputPin<T>` for a single statically-typed output, `()` for a
/// sink (`HirStateWrite`), `OutputPins` when the output *set* is only
/// known at build time (a render pass, a graph), and `Result<..>` for a
/// composite, whose expansion can fail. Keeping it an associated type is what
/// makes `pin.connect(graph.add_node(node))` a *compile*-time type check.
/// See `135-Dtn Nodes and Compiler Phases.md`, `94-Typed Node Creation.md`,
/// `104-Zero-Output IrNodes.md`, `108-Pin-Model Overhaul.md`, and
/// `117-Typed Producers.md`.
pub trait TypedHirNode: HirNode {
    type Outputs;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs;
}

/// The object-safe erased form of `TypedHirNode`, letting a container hold a
/// `Box<dyn ErasedHirNode>` of any HirNode. **Nobody implements this by
/// hand** - the blanket impl below derives it from the one `expand_into` a
/// HirNode writes.
/// It cannot be merged into `TypedHirNode`, whose associated `Outputs` would
/// have to be specified to name a `dyn` of it - see
/// `135-Dtn Nodes and Compiler Phases.md`.
pub trait ErasedHirNode: HirNode {
    fn expand_into_dyn(self: Box<Self>, graph: &mut IrGraph) -> Result<OutputPins>;
    /// `IrNode`/`IrGraph` and `HirGraph` all want `Clone`, and a
    /// `Box<dyn ErasedHirNode>` field breaks the derive - hence this (and the
    /// `Debug` supertrait on `HirNode`). The alternative, `Arc`, would give up
    /// mutation. Provided by the blanket impl; no HirNode writes it.
    fn clone_box(&self) -> Box<dyn ErasedHirNode>;
    fn as_any(&self) -> &dyn std::any::Any;
}

impl<N> ErasedHirNode for N
where
    N: TypedHirNode + Clone + 'static,
    N::Outputs: ErasedOutputs,
{
    fn expand_into_dyn(self: Box<Self>, graph: &mut IrGraph) -> Result<OutputPins> {
        graph.add_node(*self).erase()
    }
    fn clone_box(&self) -> Box<dyn ErasedHirNode> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Clone for Box<dyn ErasedHirNode> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

impl InputPinGroup for Box<dyn ErasedHirNode> {
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        (**self).input_pins()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        (**self).input_pins_mut()
    }
}

impl HirNode for Box<dyn ErasedHirNode> {
    fn label(&self) -> Option<&str> {
        (**self).label()
    }
    fn set_label(&mut self, label: String) {
        (**self).set_label(label);
    }
    fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        (**self).output_pin_specs()
    }
    fn callees(&self) -> Vec<Callee> {
        (**self).callees()
    }
}

/// Erases any `TypedHirNode::Outputs` shape into the universal named producer
/// set. Implemented once per *shape*, never per HirNode.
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

/// A sink HirNode produces nothing.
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

/// A HirNode's outputs when the output *set* is fixed at compile time: a struct of
/// named `OutputPin<Dty*>` fields, so a consumer writes `outputs.view_proj`
/// instead of `output_pin_named("view_proj")?.try_typed()?`. `descriptors()` is
/// an associated fn because `output_pin_specs()` must answer *before* expansion,
/// when no `Outputs` value exists yet.
///
/// **Never implemented by hand** - `#[derive(StaticOutputs)]` derives it from the
/// fields, along with `ErasedOutputs` and `AddressedOutputs`, so a name, a data
/// type and an output slot are each declared exactly once (the field's
/// identifier, its type, its position). That is what makes "one producer per
/// declared output" structural rather than a convention. A HirNode then reaches
/// these through `impl_ir_node!`'s multi-output form. (A blanket impl from this
/// trait is out of reach: it would overlap `ErasedOutputs`' per-shape impls.)
/// See `142-Typed Multi-Output Nodes.md`.
pub trait StaticOutputs: ErasedOutputs + Sized {
    fn descriptors() -> Vec<OutputPinSpec>;
    fn at_node(node: NodeIndex) -> Self;
}

/// Re-exported beside the trait so `use hir_graph::StaticOutputs` brings in both
/// (they live in separate namespaces), as with `HirNode` above.
pub use ir_derive::StaticOutputs;

/// The HirNode-insertion surface `IrGraph` and `HirGraph` share: adding a HirNode
/// whose output is a single pin, or an atomic of a fixed set of them - all a helper that only
/// builds atomics needs. Lets one such helper serve both a composite's `expand_into`
/// (which holds an `IrGraph`) and a caller authoring a `HirGraph`.
///
/// Deliberately narrow: the two `add_node`s differ for a *composite*, whose
/// `IrGraph` insertion expands (and so can fail) while its `HirGraph` insertion
/// defers; the one composite shared is a ValueFunction's (`add_fallible_dyn_node`), which may
/// fail on an `IrGraph` only.
/// See `138-Variable Declarations on Nodes.md`.
pub trait GraphBuilder {
    fn add_node<N, K>(&mut self, node: N) -> OutputPin<K>
    where
        N: TypedHirNode<Outputs = OutputPin<K>> + Clone + 'static,
        K: StaticPinKind + WithDataType;

    /// `add_node` for a HirNode whose single output's type is known at
    /// runtime only (`DynOutputNode`).
    fn add_dyn_node<N>(&mut self, node: N) -> OutputPin<TypedAtConstruction>
    where
        N: TypedHirNode<Outputs = OutputPin<TypedAtConstruction>> + DynOutputNode + Clone + 'static;

    /// `add_dyn_node` for a HirNode whose expansion may fail, which only an `IrGraph`
    /// expands as it adds it.
    fn add_fallible_dyn_node<N>(&mut self, node: N) -> Result<OutputPin<TypedAtConstruction>>
    where
        N: TypedHirNode<Outputs = Result<OutputPin<TypedAtConstruction>>>
            + DynOutputNode
            + Clone
            + 'static;

    /// `add_node` for an atomic HirNode of a fixed set of outputs (`StaticOutputs`).
    fn add_node_with_outputs<N, O>(&mut self, node: N) -> O
    where
        N: TypedHirNode<Outputs = O> + Clone + 'static,
        O: StaticOutputs + AddressedOutputs<N, Handle = O>;
}

impl GraphBuilder for IrGraph {
    fn add_node<N, K>(&mut self, node: N) -> OutputPin<K>
    where
        N: TypedHirNode<Outputs = OutputPin<K>> + Clone + 'static,
        K: StaticPinKind + WithDataType,
    {
        IrGraph::add_node(self, node)
    }

    fn add_dyn_node<N>(&mut self, node: N) -> OutputPin<TypedAtConstruction>
    where
        N: TypedHirNode<Outputs = OutputPin<TypedAtConstruction>> + DynOutputNode + Clone + 'static,
    {
        IrGraph::add_node(self, node)
    }

    fn add_fallible_dyn_node<N>(&mut self, node: N) -> Result<OutputPin<TypedAtConstruction>>
    where
        N: TypedHirNode<Outputs = Result<OutputPin<TypedAtConstruction>>>
            + DynOutputNode
            + Clone
            + 'static,
    {
        IrGraph::add_node(self, node)
    }

    fn add_node_with_outputs<N, O>(&mut self, node: N) -> O
    where
        N: TypedHirNode<Outputs = O> + Clone + 'static,
        O: StaticOutputs + AddressedOutputs<N, Handle = O>,
    {
        IrGraph::add_node(self, node)
    }
}

impl GraphBuilder for HirGraph {
    fn add_node<N, K>(&mut self, node: N) -> OutputPin<K>
    where
        N: TypedHirNode<Outputs = OutputPin<K>> + Clone + 'static,
        K: StaticPinKind + WithDataType,
    {
        HirGraph::add_node(self, node)
    }

    fn add_dyn_node<N>(&mut self, node: N) -> OutputPin<TypedAtConstruction>
    where
        N: TypedHirNode<Outputs = OutputPin<TypedAtConstruction>> + DynOutputNode + Clone + 'static,
    {
        HirGraph::add_node(self, node)
    }

    fn add_fallible_dyn_node<N>(&mut self, node: N) -> Result<OutputPin<TypedAtConstruction>>
    where
        N: TypedHirNode<Outputs = Result<OutputPin<TypedAtConstruction>>>
            + DynOutputNode
            + Clone
            + 'static,
    {
        Ok(HirGraph::add_node(self, node))
    }

    fn add_node_with_outputs<N, O>(&mut self, node: N) -> O
    where
        N: TypedHirNode<Outputs = O> + Clone + 'static,
        O: StaticOutputs + AddressedOutputs<N, Handle = O>,
    {
        HirGraph::add_node(self, node)
    }
}

/// A HirNode with exactly one output whose type is a runtime value rather
/// than a `Dty*` marker, so its producer is `TypedAtConstruction` and the *HirNode*
/// is the only thing that knows the type: e.g. a ValueFunction, a parameter of
/// any type. One whose output is always data implements `DataOutputNode`
/// instead. See `139-Dynamically-Typed Source Nodes.md`.
pub trait DynOutputNode {
    fn pin_type(&self) -> PinType;
}

/// A `DynOutputNode` whose output is data, never a ValueFunction: e.g. a
/// constant or a stored read of a runtime type, a match on an option.
pub trait DataOutputNode {
    fn data_type(&self) -> DataType;
}

impl<N: DataOutputNode> DynOutputNode for N {
    fn pin_type(&self) -> PinType {
        PinType::Data(self.data_type())
    }
}

/// Rebuilds a HirNode's `Outputs` shape from the address it was stored at, *before*
/// it expands - what a `HirGraph` hands back, since it keeps its children
/// unexpanded. Implemented once per shape, never per HirNode, mirroring
/// `ErasedOutputs`. `Result<..>` unwraps: nothing has expanded yet, so nothing
/// can have failed, and the caller shouldn't write an always-`Ok` `?`.
///
/// Parameterized by the HirNode so an impl can *ask* it for what only it knows -
/// which is what lets a dynamically-typed source hand back a single
/// `OutputPin<TypedAtConstruction>` rather than a producer set, with no invented
/// fallback data type. See `139-Dynamically-Typed Source Nodes.md`.
pub trait AddressedOutputs<N> {
    type Handle;
    fn at_address(index: NodeIndex, node: &N) -> Self::Handle;
}

impl<N, K: StaticPinKind + WithDataType> AddressedOutputs<N> for OutputPin<K> {
    type Handle = OutputPin<K>;
    fn at_address(index: NodeIndex, _node: &N) -> Self::Handle {
        OutputPin::new(OutputPinAddress::new(index))
    }
}

/// No overlap with the `StaticPinKind` impl above: `TypedAtConstruction`
/// deliberately isn't one (its `Stored` is a `PinType`, not `()`), so the two
/// `Self` types are disjoint.
impl<N: DynOutputNode> AddressedOutputs<N> for OutputPin<TypedAtConstruction> {
    type Handle = OutputPin<TypedAtConstruction>;
    fn at_address(index: NodeIndex, node: &N) -> Self::Handle {
        OutputPin::new_typed(OutputPinAddress::new(index), node.pin_type())
    }
}

/// A sink HirNode produces nothing.
impl<N> AddressedOutputs<N> for () {
    type Handle = ();
    fn at_address(_index: NodeIndex, _node: &N) -> Self::Handle {}
}

impl<N: HirNode> AddressedOutputs<N> for OutputPins {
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
