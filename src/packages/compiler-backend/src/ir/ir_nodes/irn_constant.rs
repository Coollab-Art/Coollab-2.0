use crate::ir::{IntoIrNode, InputPinView, IrNode, IrNodeView, IrOutputPin, NodeRef};
use runtime::operations::prelude::*;
use values::prelude::Value;

/// The erased `Constant` payload stored in the graph: a fixed value, its
/// data type recovered from the value. Built via the typed `IrnConstant<V>`.
#[derive(Debug, Clone)]
pub struct ConstantSource {
    pub value: Value,
}

// Sources: no label, no input pins, one output pin carrying their data type.

impl IrNodeView for ConstantSource {
    fn label(&self) -> Option<&str> {
        None
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::of_value(&self.value))]
    }
}

/// A fixed value baked into the graph. Generic over the value type so `add_node`
/// infers the output data type (`IrnConstant::new(PathValue::new(..))` ->
/// `OutputPin<Path>`).
pub struct IrnConstant<V> {
    pub value: V,
}

impl<V: TypedValue> IrnConstant<V> {
    pub fn new(value: V) -> Self {
        Self { value }
    }
}

impl<V: TypedValue> IntoIrNode for IrnConstant<V> {
    type Outputs = NodeRef<V::DataType>;
    fn into_node(self) -> IrNode {
        IrNode::Constant(ConstantSource {
            value: self.value.into_value(),
        })
    }
    fn make_outputs(base: NodeIndex) -> Self::Outputs {
        NodeRef::new(base)
    }
}
