use super::require_nodes;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use crate::document::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Select these nodes and nothing else - an empty set deselects everything.
/// Selection is view state, so this is not undoable; it exists so a script
/// or an agent can drive the selection-dependent commands, and so the
/// preview, which follows a lone selected node, can be pointed at one.
#[derive(Deserialize, JsonSchema)]
pub struct Select {
    pub nodes: BTreeSet<NodeId>,
}

impl Command for Select {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.node_graph.set_selection(self.nodes);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_nodes(ctx, self.nodes.iter())
    }

    fn display_name(&self) -> String {
        if self.nodes.is_empty() {
            "Deselect all".to_owned()
        } else {
            "Select nodes".to_owned()
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Select {
    // TODO(Editor) an edit only while the selection decides which node the
    // preview renders; `Mutates::EditorState` once the output is chosen properly.
    const MUTATES: Mutates = Mutates::Document;
}
