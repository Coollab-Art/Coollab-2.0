use super::{available_node, connect_edits};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredId, WirePlug, output_id, output_ui_node_pin, output_ui_nodes};
use egui_noodle::{OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Error, OptionExt, Result, user_error};

/// Wire a node into an Output node of its scene - what double-clicking a
/// node does. Its first main output that plugs goes into the Output the
/// preview shows, else into the first other Output it plugs into; whatever
/// that Output took before goes, in the same undo entry.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectToOutput {
    /// The node to wire. Left out, the one node selected.
    #[serde(default)]
    pub node: Option<AuthoredId>,
}

impl Command for ConnectToOutput {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let wire = wire_to_output(ctx, self.node)
            .ok()
            .internal_context("wiring into the scene's output, which availability refuses")?;
        for edit in connect_edits(ctx.document, wire) {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match wire_to_output(ctx, self.node) {
            Ok(wire) if ctx.document.shows_wire(wire) => {
                Availability::nothing_to_do("that node is already wired into the scene's output")
            }
            Ok(_) => Availability::Available,
            Err(unavailable) => unavailable,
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

/// The wire [`ConnectToOutput`] makes from the UiNode `node`, or else the one
/// selected; why it cannot run when there is none.
fn wire_to_output(
    ctx: &CommandContext,
    node: Option<AuthoredId>,
) -> std::result::Result<Wire<AuthoredId>, Availability> {
    let (node, kind) = available_node(ctx, node)?;
    if kind.as_output().is_some() {
        return Err(Availability::nothing_to_do(
            "an Output node cannot be wired into an Output node",
        ));
    }
    let document = &*ctx.document;
    let (Some(scene), Some(graph), Some(ui_node)) = (
        document.scene_of(node),
        document.graph_of(node),
        document.node(node),
    ) else {
        return Err(Availability::unavailable(format!(
            "node {node} is in no scene"
        )));
    };
    let Some(interface) = ui_node.payload.interface() else {
        return Err(Availability::nothing_to_do(format!(
            "the pins of node {node} are not known yet"
        )));
    };
    let mut outputs = output_ui_nodes(graph);
    if outputs.is_empty() {
        return Err(Availability::from(
            &user_error!("this scene has no Output node").fix("add an Output node to the scene"),
        ));
    }
    // The Output the preview shows first; a stable sort keeps the others in
    // the order the scene lists them.
    let picked = ctx.node_graph.picked_output_of(scene);
    outputs.sort_by_key(|output| Some(&output.id) != picked);
    let candidates: Vec<Wire<AuthoredId>> = (outputs.iter())
        .flat_map(|output| {
            interface.main_outputs().into_iter().map(|from| Wire {
                from: OutPin {
                    node,
                    output: output_id(from.contract.id.as_str()),
                },
                to: output_ui_node_pin(output.node),
            })
        })
        .collect();
    let plugs: Vec<WirePlug> = (candidates.iter())
        .map(|wire| document.compute_plug(wire.from, wire.to))
        .collect();
    // A wire known to plug wins over one whose types are not known yet.
    let chosen = (candidates.iter().zip(&plugs))
        .find(|(_, plug)| plug.plugs())
        .or_else(|| {
            (candidates.iter().zip(&plugs)).find(|(_, plug)| matches!(plug, WirePlug::Unknown))
        });
    if let Some((wire, _)) = chosen {
        return Ok(*wire);
    }
    let refusal = plugs.into_iter().find_map(|plug| match plug {
        WirePlug::Refused { error, .. } => Some(error),
        WirePlug::Allowed(_) | WirePlug::Bridged { .. } | WirePlug::Unknown => None,
    });
    let error: Error = match refusal {
        Some(error) => error.context(format!(
            "no output of node {node} plugs into an Output node of its scene"
        )),
        None => user_error!("node {node} has no output to wire"),
    };
    Err(Availability::from(&error.fix(
        "wire it through a node converting its output, or add an Output node of its type",
    )))
}
