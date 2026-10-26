use super::connect_edits;
use crate::command::commands::add_portable_nodes;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{NodeId, PortableNodes};
use egui_noodle::{InPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::{OptionExt, Result};

/// Copy nodes right below themselves and select the copies, leaving the
/// clipboard alone. A copy keeps the wires between the nodes, and is fed by
/// what fed its original from outside them: a duplicated branch is fed like
/// the original.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Duplicate {
    pub nodes: BTreeSet<NodeId>,
}

/// Between the originals and their copies.
const GAP: f32 = 40.0;

impl Command for Duplicate {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = self
            .nodes
            .iter()
            .find_map(|node| ctx.document.scene_of(*node))
            .internal_context("duplicating nodes of no scene, which availability refuses")?;
        let portable = PortableNodes::of(ctx.document, &self.nodes);
        // Drawn, nodes have a size; a client's not drawn yet only a position.
        let layout = &ctx.node_graph.canvas.layout().nodes;
        let height = portable
            .bounds(|id| layout.get(&id).map(|node| node.rect))
            .map_or(0.0, |bounds| bounds.height());
        let added = add_portable_nodes(ctx, portable, scene, egui::vec2(0.0, height + GAP))?;

        // What fed the originals from outside them feeds their copies.
        let incoming: Vec<Wire<_>> = ctx
            .document
            .graph_of(*added.keys().next().internal_context("duplicated no node")?)
            .map(|graph| {
                graph
                    .wires()
                    .iter()
                    .filter(|wire| !added.contains_key(&wire.from.node))
                    .filter_map(|wire| {
                        let to = InPin {
                            node: *added.get(&wire.to.node)?,
                            input: wire.to.input,
                        };
                        Some(Wire {
                            from: wire.from,
                            to,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        for wire in incoming {
            for edit in connect_edits(ctx.document, wire) {
                ctx.apply(edit)?;
            }
        }
        ctx.node_graph.set_selection(added.into_values().collect());
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_some_nodes(ctx, &self.nodes)
    }

    fn display_name(&self) -> String {
        "Duplicate".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Duplicate {
    const RISK: Risk = Risk::Undoable;
}
