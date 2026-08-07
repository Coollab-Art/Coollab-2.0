use crate::ir::{
    DataNode, IntoIrNode, IrGraph, IrNode, OutputPin, OutputPinAddress, OutputPinSpec,
    StaticPinKind, TypedDataNode,
};
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;
use variables::prelude::VariableId;

/// The erased `Variable` payload stored in the graph. `data_type` is the type the
/// consumer expects; a runtime type mismatch is reported at resolution, not here.
/// Built via the typed `DtnVariable<T>`.
#[derive(Debug, Clone, DataNode)]
pub struct VariableSource {
    pub id: VariableId,
    pub data_type: DataType,
}

impl VariableSource {
    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type)]
    }
}

/// Reads the current value of a blackboard variable. The data type `T` is the
/// type the consumer expects (checked against the real value at resolution).
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
pub struct DtnVariable<T: WithDataType> {
    pub id: VariableId,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> DtnVariable<T> {
    pub fn new(id: VariableId) -> Self {
        Self {
            id,
            data_type: PhantomData,
        }
    }
}

/// A source: no inputs, one output typed by `T` - the same `T::DATA_TYPE`
/// `into_node` bakes into the erased payload.
impl<T: WithDataType> DtnVariable<T> {
    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", T::DATA_TYPE)]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnVariable<T> {
    fn into_node(self) -> IrNode {
        IrNode::Variable(VariableSource {
            id: self.id,
            data_type: T::DATA_TYPE,
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnVariable<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.push(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}
