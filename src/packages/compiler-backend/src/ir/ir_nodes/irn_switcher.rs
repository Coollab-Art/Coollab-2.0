// See `54-Switcher Node.md`

use crate::ir::{image_output, ir_input_pins, IrNode, IrNodeView, IrOutputPin};
use variables::prelude::VariableId;

/// See `54-Switcher Node.md`. Each scene is an alternative sub-sequence (a
/// self-contained generator node); only the active one runs.
#[derive(Debug, Clone)]
pub struct IrnSwitcher {
    pub label: Option<String>,
    pub subgraphs: Vec<IrNode>,
    pub active_subgraph_variable_id: VariableId,
    pub variables_per_subgraph: Vec<Vec<VariableId>>,
    pub reset_time_on_scene_change_variable_id: VariableId,
}

impl IrNodeView for IrnSwitcher {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!();
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}
