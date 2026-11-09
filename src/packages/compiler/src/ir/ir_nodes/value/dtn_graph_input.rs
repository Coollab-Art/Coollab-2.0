use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinAddress, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;

/// The erased `GraphInput` payload stored in the graph, read by `slot`.
/// `data_type` is what the parent wires (Image for a subgraph image input, Buffer
/// for a PerChannel channel). Built via the typed `DtnGraphInput<T>`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnGraphInputDyn {
    pub slot: usize,
    pub data_type: DataType,
}

impl DtnGraphInputDyn {
    pub fn new(slot: usize, data_type: DataType) -> Self {
        Self { slot, data_type }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type.clone())]
    }
}

/// Goes into either graph with a plain `add_node`, like every other node - the
/// typed `DtnGraphInput<T>` is the statically-known form of the same thing.
impl TypedDataNode for DtnGraphInputDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let data_type = self.data_type.clone();
        let index = graph.add_erased_node(IrNode::GraphInput(self));
        OutputPin::new_typed(OutputPinAddress::new(index), data_type)
    }
}

impl DynOutputNode for DtnGraphInputDyn {
    fn data_type(&self) -> DataType {
        self.data_type.clone()
    }
}

/// Supplied by the enclosing context (a Switcher scene / PerChannel loop). The
/// data type `T` is what the parent wires into this slot.
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
pub struct DtnGraphInput<T: WithDataType> {
    pub slot: usize,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> DtnGraphInput<T> {
    pub fn new(slot: usize) -> Self {
        Self {
            slot,
            data_type: PhantomData,
        }
    }
}

/// A source: no inputs, one output typed by `T` - the same `T::data_type()`
/// `into_node` bakes into the erased payload.
impl<T: WithDataType> DtnGraphInput<T> {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", T::data_type())]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnGraphInput<T> {
    fn into_node(self) -> IrNode {
        IrNode::GraphInput(DtnGraphInputDyn {
            slot: self.slot,
            data_type: T::data_type(),
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnGraphInput<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.add_erased_node(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}
