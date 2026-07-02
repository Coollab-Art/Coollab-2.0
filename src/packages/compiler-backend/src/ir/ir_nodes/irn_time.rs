use crate::ir::{impl_ir_node, InputPinView, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;
use variables::prelude::VariableId;

/// Reads a scalar field (time or delta-time) of a `Time` blackboard variable as
/// a `Float`. Lowers to `Source::TimeField`.
#[derive(Debug, Clone)]
pub struct IrnTime {
    pub id: VariableId,
    pub field: TimeField,
}

impl IrnTime {
    pub fn new(id: VariableId, field: TimeField) -> Self {
        Self { id, field }
    }
}

impl IrNodeView for IrnTime {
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
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnTime => Float, Time);
