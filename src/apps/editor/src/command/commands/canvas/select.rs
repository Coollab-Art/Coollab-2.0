use super::require_nodes;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use egui_noodle::{Selection, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Select these nodes and wires and nothing else - both empty deselects
/// everything. Selection is view state, so this is not undoable; it exists
/// so a script or an agent can drive the selection-dependent commands and
/// the Inspector, and so the preview, which follows a lone selected node,
/// can be pointed at one.
#[derive(Deserialize, JsonSchema)]
pub struct Select {
    pub nodes: BTreeSet<NodeId>,
    #[serde(default)]
    #[schemars(with = "BTreeSet<schema::Wire>")]
    pub wires: BTreeSet<Wire<NodeId>>,
}

impl Command for Select {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.node_graph.set_selection(Selection {
            nodes: self.nodes,
            wires: self.wires,
        });
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let unavailable @ Availability::Unavailable { .. } =
            require_nodes(ctx, self.nodes.iter())
        {
            return unavailable;
        }
        match self
            .wires
            .iter()
            .find(|wire| ctx.document.projected_plug(**wire).is_none())
        {
            Some(wire) => Availability::Unavailable {
                reason: format!(
                    "no wire goes from node {} into node {} that way",
                    wire.from.node, wire.to.node
                ),
            },
            None => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        if self.nodes.is_empty() && self.wires.is_empty() {
            "Deselect all".to_owned()
        } else {
            "Select".to_owned()
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Select {
    // TODO(Editor) an edit only while the selection decides which UiNode the
    // preview renders; `Risk::NonDestructive` once the output is chosen properly.
    const RISK: Risk = Risk::Undoable;
}
