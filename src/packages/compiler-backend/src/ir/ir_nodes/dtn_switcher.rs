// See `54-Switcher Node.md`

use crate::ir::{AnyDataNode, DataNode, InputPinView, OutputPinSpec, impl_ir_node};
use runtime::operations::prelude::*;
use variables::prelude::VariableId;

/// See `54-Switcher Node.md`. Each scene is an alternative sub-sequence (a
/// self-contained generator node); only the active one runs.
#[derive(Debug, Clone)]
pub struct DtnSwitcher {
    pub label: Option<String>,
    /// One scene per switchable branch - each a separate compilation unit, held
    /// **unexpanded** (see `compile`). Signature: no parameters, one Image out.
    pub subgraphs: Vec<Box<dyn AnyDataNode>>,
    pub active_subgraph_variable_id: VariableId,
    pub variables_per_subgraph: Vec<Vec<VariableId>>,
    pub reset_time_on_scene_change_variable_id: VariableId,
}

impl DataNode for DtnSwitcher {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnSwitcher => Image, Switcher);
