use super::delete_edits;
use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{NodeId, PortableNodes};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Put nodes on the clipboard, as `graph.copy` does, and remove them with
/// their wires, but for those playing the scene's part, which stay.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    pub nodes: BTreeSet<NodeId>,
}

impl Command for Cut {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let text = PortableNodes::of(ctx.document, &self.nodes, project_folder(ctx))
            .to_clipboard_text()?;
        let nodes: Vec<NodeId> = self.nodes.into_iter().collect();
        for edit in delete_edits(ctx.document, &nodes, &[], &[]) {
            ctx.apply(edit)?;
        }
        ctx.ui.ctx().copy_text(text);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match super::require_some_nodes(ctx, &self.nodes) {
            Availability::Available => {
                let nodes: Vec<NodeId> = self.nodes.iter().copied().collect();
                super::require_some_unlocked(ctx, &nodes)
            }
            unavailable @ Availability::Unavailable { .. } => unavailable,
        }
    }

    fn display_name(&self) -> String {
        "Cut".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Cut {
    const RISK: Risk = Risk::Undoable;
}
