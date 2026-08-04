use crate::ir::{
    DataNode, InputPinView, IntoIrNode, IrGraph, IrNode, OutputPin, OutputPinAddress,
    OutputPinSpec, StaticPinKind, TypedDataNode,
};
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;

/// The erased `GraphInput` payload stored in the graph, read by `slot`.
/// `data_type` is what the parent wires (Image for a subgraph image input, Buffer
/// for a PerChannel channel). Built via the typed `DtnGraphInput<T>`.
#[derive(Debug, Clone)]
pub struct GraphInputSource {
    pub slot: usize,
    pub data_type: DataType,
}

impl DataNode for GraphInputSource {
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

/// Supplied by the enclosing context (a Switcher scene / PerChannel loop). The
/// data type `T` is what the parent wires into this slot.
#[derive(Derivative)]
#[derivative(Debug, Clone)]
pub struct DtnGraphInput<T> {
    pub slot: usize,
    data_type: PhantomData<T>,
}

impl<T> DtnGraphInput<T> {
    pub fn new(slot: usize) -> Self {
        Self {
            slot,
            data_type: PhantomData,
        }
    }
}

/// A source: no inputs, one output typed by `T` - the same `T::DATA_TYPE`
/// `into_node` bakes into the erased payload.
impl<T: WithDataType> DataNode for DtnGraphInput<T> {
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

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnGraphInput<T> {
    fn into_node(self) -> IrNode {
        IrNode::GraphInput(GraphInputSource {
            slot: self.slot,
            data_type: T::DATA_TYPE,
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnGraphInput<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.push(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}
