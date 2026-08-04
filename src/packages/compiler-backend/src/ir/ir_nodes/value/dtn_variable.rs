use crate::ir::{
    DataNode, InputPinView, IntoIrNode, IrGraph, IrNode, OutputPin, OutputPinAddress,
    OutputPinSpec, StaticPinKind, TypedDataNode,
};
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;
use variables::prelude::VariableId;

/// The erased `Variable` payload stored in the graph. `data_type` is the type the
/// consumer expects; a runtime type mismatch is reported at resolution, not here.
/// Built via the typed `DtnVariable<T>`.
#[derive(Debug, Clone)]
pub struct VariableSource {
    pub id: VariableId,
    pub data_type: DataType,
}

impl DataNode for VariableSource {
    fn label(&self) -> Option<&str> {
        None
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type)]
    }
}

/// Reads the current value of a blackboard variable. The data type `T` is the
/// type the consumer expects (checked against the real value at resolution).
#[derive(Derivative)]
#[derivative(Debug, Clone)]
pub struct DtnVariable<T> {
    pub id: VariableId,
    data_type: PhantomData<T>,
}

impl<T> DtnVariable<T> {
    pub fn new(id: VariableId) -> Self {
        Self {
            id,
            data_type: PhantomData,
        }
    }
}

/// A source: no inputs, one output typed by `T` - the same `T::DATA_TYPE`
/// `into_node` bakes into the erased payload.
impl<T: WithDataType> DataNode for DtnVariable<T> {
    fn label(&self) -> Option<&str> {
        None
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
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
