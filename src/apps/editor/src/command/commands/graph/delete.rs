use super::delete_edits;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredId, Document, input_id};
use egui_noodle::{InPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Remove nodes and wires, closing the chains the nodes sat in: deleting `B`
/// out of `A -> B -> C` leaves `A -> C`. The canvas works the reconnections
/// out (`Graph::reconnections_over`); nodes and wires already gone are skipped rather
/// than refused, since a delete of what is left is still what was meant.
/// A node playing the scene's part (its template's Inputs and Outputs) can't
/// be named: the canvas never does.
#[derive(Deserialize, JsonSchema)]
pub struct Delete {
    pub nodes: Vec<AuthoredId>,
    /// Wires to remove that touch none of `nodes` - those go with the node.
    #[schemars(with = "Vec<schema::Wire>")]
    pub wires: Vec<Wire<AuthoredId>>,
    /// The wires closing the chains `nodes` sat in.
    #[schemars(with = "Vec<schema::Wire>")]
    #[serde(alias = "bridges")]
    pub reconnections: Vec<Wire<AuthoredId>>,
}

impl Delete {
    /// Removes the wire into `input` of `node`; nothing when there is none.
    pub fn unplugging(document: &Document, node: AuthoredId, input: &SlotId) -> Self {
        let to = InPin {
            node,
            input: input_id(input.as_str()),
        };
        Self {
            nodes: Vec::new(),
            wires: document.wire_into(to).into_iter().collect(),
            reconnections: Vec::new(),
        }
    }
}

impl Command for Delete {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let edits = delete_edits(ctx.document, &self.nodes, &self.wires, &self.reconnections);
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.nodes.is_empty() && self.wires.is_empty() {
            return Availability::nothing_to_do(
                "nothing is selected - select a node or a wire first",
            );
        }
        super::require_none_locked(ctx, &self.nodes)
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
