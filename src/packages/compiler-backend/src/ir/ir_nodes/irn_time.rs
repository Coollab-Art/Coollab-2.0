use crate::ir::{ir_input_pins, IrNodeView, IrOutputPin};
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
    ir_input_pins!();
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::Float)]
    }
}
