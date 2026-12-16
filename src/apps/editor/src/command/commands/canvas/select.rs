use super::require_nodes;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use crate::node_graph::GridSelection;
use egui_noodle::{Selection, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Select these nodes and wires and nothing else - both empty deselects
/// everything. A node hidden inside another (a function picked for its input)
/// selects the one showing it, and a wire touching it is left out. A clip of a
/// Switcher, or a node nested in one or in a layer, selects that clip or layer
/// alone, on its Switcher's grid.
/// Selection is view state, so this is not undoable; it exists
/// so a script or an agent can drive the selection-dependent commands, the
/// Inspector and the Table tab. The preview does not follow it: it shows
/// the scene's Output node.
#[derive(Deserialize, JsonSchema)]
pub struct Select {
    pub nodes: BTreeSet<NodeId>,
    #[serde(default)]
    #[schemars(with = "BTreeSet<schema::Wire>")]
    pub wires: BTreeSet<Wire<NodeId>>,
}

impl Command for Select {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let in_grid = (self.nodes.iter())
            .find_map(|node| GridSelection::showing(ctx.document, (*node).into()));
        if let Some(selected) = in_grid {
            ctx.node_graph.select_in_grid(ctx.document, selected);
            return Ok(CommandOutput::Nothing.into());
        }
        if self.nodes.is_empty() && self.wires.is_empty() {
            ctx.node_graph.deselect();
            return Ok(CommandOutput::Nothing.into());
        }
        ctx.node_graph.set_selection(
            ctx.document,
            Selection {
                nodes: self.nodes,
                wires: self.wires,
            },
        );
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
            Some(wire) => Availability::unavailable(format!(
                "no wire goes from node {} into node {} that way",
                wire.from.node, wire.to.node
            )),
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
    const RISK: Risk = Risk::NonDestructive;
}
