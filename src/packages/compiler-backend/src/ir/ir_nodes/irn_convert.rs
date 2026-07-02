use crate::ir::{
    ErasedValuePin, InputPinView, IntoIrNode, IrInputPin, IrNode, IrNodeView, IrOutputPin, NodeRef,
};
use runtime::operations::prelude::*;
use std::marker::PhantomData;

/// The erased `Convert` payload stored in the graph: converts its input value to
/// `to`. Built via the typed `IrnConvert<From, To>`. The conversion itself lives
/// in `convert_value` (runtime); `lower` rejects an unsupported `from -> to`.
#[derive(Debug, Clone)]
pub struct ConvertNode {
    pub input: ErasedValuePin,
    pub to: DataType,
}

impl IrNodeView for ConvertNode {
    fn label(&self) -> Option<&str> {
        None
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![&self.input]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![&mut self.input]
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", self.to)]
    }
}

/// Converts a value pin from `From` to `To`. Build, wire its `input` pin, then
/// `add_node`. Pin typing is compile-time checked; whether the `From -> To`
/// conversion is supported is validated at lower time. See `94-Typed Node Creation.md`
/// and `97-ImageSize Value and Conversions.md`.
pub struct IrnConvert<From, To> {
    pub input: IrInputPin<From>,
    to: PhantomData<To>,
}

impl<From, To> IrnConvert<From, To> {
    pub fn new() -> Self {
        Self {
            input: IrInputPin::new("input"),
            to: PhantomData,
        }
    }
}

impl<From, To> Default for IrnConvert<From, To> {
    fn default() -> Self {
        Self::new()
    }
}

impl<From: WithDataType, To: WithDataType> IntoIrNode for IrnConvert<From, To> {
    type Outputs = NodeRef<To>;
    fn into_node(self) -> IrNode {
        let mut input = ErasedValuePin::new("input", From::DATA_TYPE);
        input.set_from(self.input.from);
        IrNode::Convert(ConvertNode {
            input,
            to: To::DATA_TYPE,
        })
    }
    fn make_outputs(base: NodeIndex) -> Self::Outputs {
        NodeRef::new(base)
    }
}
