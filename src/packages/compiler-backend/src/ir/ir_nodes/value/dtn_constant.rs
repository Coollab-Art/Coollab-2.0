use crate::ir::{InputPinView, IntoIrNode, IrNode, DataNode, OutputPinSpec, NodeIndex, OutputPin, OutputPinAddress, StaticPinKind};
use runtime::operations::prelude::*;
use values::prelude::Value;

/// A fixed value baked into the graph. Generic over the value type so `add_node`
/// infers the output data type (`DtnConstant::new(PathValue::new(..))` ->
/// `OutputPin<Path>`).
pub struct DtnConstant<V> {
    pub value: V,
}

impl<V: TypedValue> DtnConstant<V> {
    pub fn new(value: V) -> Self {
        Self { value }
    }
}

impl<V: TypedValue> IntoIrNode for DtnConstant<V>
where
    V::DataType: StaticPinKind,
{
    type Outputs = OutputPin<V::DataType>;
    fn into_node(self) -> IrNode {
        IrNode::Constant(ConstantSource {
            value: self.value.into_value(),
        })
    }
    fn make_outputs(base: NodeIndex, _node: &IrNode) -> Self::Outputs {
        OutputPin::new(OutputPinAddress::new(base))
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
        vec![OutputPinSpec::new("output", DataType::of_value(&self.value))]
    }
}
