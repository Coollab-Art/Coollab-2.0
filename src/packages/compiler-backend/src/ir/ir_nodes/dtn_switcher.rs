// See `54-Switcher Node.md`

use crate::ir::{ErasedDataNode, DataNode, impl_ir_node};
use runtime::operations::prelude::*;
use variables::prelude::VariableId;

/// See `54-Switcher Node.md`. Each scene is an alternative sub-sequence (a
/// self-contained generator node); only the active one runs.
#[derive(Debug, Clone, DataNode)]
pub struct DtnSwitcher {
    pub label: Option<String>,
    /// One scene per switchable branch - each a separate compilation unit, held
    /// **unexpanded** (see `compile`). Signature: no parameters, one Image out.
    pub subgraphs: Vec<Box<dyn ErasedDataNode>>,
    pub active_subgraph_variable_id: VariableId,
    pub variables_per_subgraph: Vec<Vec<VariableId>>,
    pub reset_time_on_scene_change_variable_id: VariableId,
}

impl_ir_node!(DtnSwitcher => Image, Switcher);
