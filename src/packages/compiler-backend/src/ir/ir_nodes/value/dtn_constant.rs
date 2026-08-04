use crate::ir::{
    DataNode, InputPinView, IntoIrNode, IrGraph, IrNode, OutputPin, OutputPinAddress,
    OutputPinSpec, StaticPinKind, TypedDataNode,
};
use derivative::Derivative;
use runtime::operations::prelude::*;
use values::prelude::Value;

/// A fixed value baked into the graph. Generic over the value type so `add_node`
/// infers the output data type (`DtnConstant::new(PathValue::new(..))` ->
/// `OutputPin<Path>`).
#[derive(Derivative)]
#[derivative(Debug, Clone)]
pub struct DtnConstant<V> {
    pub value: V,
}

impl<V: TypedValue> DtnConstant<V> {
    pub fn new(value: V) -> Self {
        Self { value }
    }
}

/// A source: no inputs, one output typed by `V` - the same single source of
/// truth `into_node` bakes into the erased `ConstantSource`.
impl<V: TypedValue + std::fmt::Debug> DataNode for DtnConstant<V>
where
    V::DataType: WithDataType,
{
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
        vec![OutputPinSpec::new("output", V::DataType::DATA_TYPE)]
    }
}

impl<V: TypedValue> IntoIrNode for DtnConstant<V>
where
    V::DataType: StaticPinKind,
{
    fn into_node(self) -> IrNode {
        IrNode::Constant(ConstantSource {
            value: self.value.into_value(),
        })
    }
}

/// The erased `Constant` payload stored in the graph: a fixed value, its
/// data type recovered from the value. Built via the typed `DtnConstant<V>`.
#[derive(Debug, Clone)]
pub struct ConstantSource {
    pub value: Value,
}

impl DataNode for ConstantSource {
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
        vec![OutputPinSpec::new(
            "output",
            DataType::of_value(&self.value),
        )]
    }
}

impl<V: TypedValue + std::fmt::Debug + Clone> TypedDataNode for DtnConstant<V>
where
    V::DataType: StaticPinKind + WithDataType,
{
    type Outputs = OutputPin<V::DataType>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.push(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}
