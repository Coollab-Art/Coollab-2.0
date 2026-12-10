use super::{connect_edits, node_or_selected, require_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{NodeId, input_id, output_id};
use crate::node_graph::output_ui_nodes;
use coollab_formats::GRAPH_UI_NODE_PIN;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result, user_error};

/// Wire a node into an Output node of its scene - what double-clicking a
/// node does. Its first main output that plugs goes into the Output the
/// preview shows, else into the first other Output it plugs into; whatever
/// that Output took before goes, in the same undo entry.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectToOutput {
    /// The node to wire. Left out, the one node selected.
    #[serde(default)]
    pub node: Option<NodeId>,
}

impl Command for ConnectToOutput {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let wire = wire_to_output(ctx, self.node)?;
        for edit in connect_edits(ctx.document, wire) {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let Some(node) = self.node
            && let unavailable @ Availability::Unavailable { .. } = require_nodes(ctx, [&node])
        {
            return unavailable;
        }
        if let Some(node) = node_or_selected(ctx, self.node)
            && (ctx.document.node(node))
                .is_some_and(|node| node.payload.kind().as_output().is_some())
        {
            return Availability::nothing_to_do("an Output node is already the scene's output");
        }
        match wire_to_output(ctx, self.node) {
            Ok(wire) if ctx.document.shows_wire(wire) => {
                Availability::nothing_to_do("that node is already wired into the scene's output")
            }
            wire => Availability::from(&wire),
        }
    }

    fn display_name(&self) -> String {
        "Connect to the scene's output".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ConnectToOutput {
    const RISK: Risk = Risk::Undoable;
}

/// The wire [`ConnectToOutput`] makes from `node`, or else the node selected;
/// why there is none.
fn wire_to_output(ctx: &CommandContext, node: Option<NodeId>) -> Result<Wire<NodeId>> {
    let document = &ctx.document;
    let node = node_or_selected(ctx, node)
        .ok_or_else(|| user_error!("no node is selected").fix("click a node, or pass `node`"))?;
    let graph = document
        .graph_of(node)
        .with_internal_context(|| format!("node {node} is in no scene"))?;
    let placed = document
        .node(node)
        .with_internal_context(|| format!("node {node} is gone"))?;
    let outputs = output_ui_nodes(graph);
    if outputs.is_empty() {
        return Err(
            user_error!("this scene has no Output node").fix("add an Output node to the scene")
        );
    }
    // The Output the preview shows first, then the others in the order the
    // scene lists them.
    let previewed = (ctx.node_graph.previewed_output(document)).map(|output| output.node);
    let targets = (outputs.iter().map(|output| output.node))
        .filter(|output| Some(*output) == previewed)
        .chain(
            (outputs.iter().map(|output| output.node)).filter(|output| Some(*output) != previewed),
        )
        .filter(|output| *output != node)
        .map(|output| InPin {
            node: output,
            input: input_id(GRAPH_UI_NODE_PIN),
        });
    let sources: Vec<OutPin<NodeId>> = (placed.payload.interface())
        .map(|interface| interface.main_outputs())
        .unwrap_or_default()
        .into_iter()
        .map(|output| OutPin {
            node,
            output: output_id(output.contract.id.as_str()),
        })
        .collect();
    targets
        .flat_map(|to| sources.iter().map(move |from| Wire { from: *from, to }))
        .find(|wire| {
            (document.compute_plug(wire.from, wire.to))
                .verify_plugs_or_unknown()
                .is_ok()
        })
        .ok_or_else(|| user_error!("no output of this node plugs into an Output node of its scene"))
}
