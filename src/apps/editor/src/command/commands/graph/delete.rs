use super::delete_edits;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use egui_noodle::Wire;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Remove nodes and wires, closing the chains the nodes sat in: deleting `B`
/// out of `A -> B -> C` leaves `A -> C`. The canvas works the bridges out
/// (`Graph::bridges_over`); nodes and wires already gone are skipped rather
/// than refused, since a delete of what is left is still what was meant.
/// The nodes playing the scene's part (its template's Inputs and Outputs)
/// stay, with what they feed.
#[derive(Deserialize, JsonSchema)]
pub struct Delete {
    pub nodes: Vec<NodeId>,
    /// Wires to remove that touch none of `nodes` - those go with the node.
    #[schemars(with = "Vec<schema::Wire>")]
    pub wires: Vec<Wire<NodeId>>,
    #[schemars(with = "Vec<schema::Wire>")]
    pub bridges: Vec<Wire<NodeId>>,
}

impl Command for Delete {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let edits = delete_edits(ctx.document, &self.nodes, &self.wires, &self.bridges);
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.nodes.is_empty() && self.wires.is_empty() {
            return Availability::Unavailable {
                reason: "nothing is selected - select a node or a wire first".to_owned(),
            };
        }
        match self.wires.is_empty() {
            true => super::require_some_unlocked(ctx, &self.nodes),
            false => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        match (self.nodes.len(), self.wires.len()) {
            (1, 0) => "Delete node".to_owned(),
            (0, 1) => "Delete wire".to_owned(),
            (nodes, 0) => format!("Delete {nodes} nodes"),
            (0, wires) => format!("Delete {wires} wires"),
            (nodes, wires) => format!("Delete {nodes} nodes and {wires} wires"),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Delete {
    const RISK: Risk = Risk::Undoable;
}
