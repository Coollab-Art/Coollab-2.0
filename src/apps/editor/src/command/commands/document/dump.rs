use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, NodeId, ProjectedNode, StoredKind};
use crate::node_graph::{NodeGraphState, ViewSelection};
use coollab_formats::InlineScene;
use egui_noodle::Node;
use scene_format::Placed;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// The whole document as JSON: every node with its id, the scene it places
/// and its position, every wire, and which node the preview shows. What a driver
/// reads back to see what its commands did.
#[derive(Deserialize, JsonSchema)]
pub struct Dump;

impl Command for Dump {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandOutput::Json(document_json(ctx.document, ctx.node_graph)).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Dump the document".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// The whole document as JSON: what `document.dump` answers.
fn document_json(document: &Document, node_graph: &NodeGraphState) -> serde_json::Value {
    let scenes: Vec<serde_json::Value> = document
        .authored_scenes()
        .map(|(id, scene, graph)| {
            let nodes: Vec<serde_json::Value> = graph
                .nodes()
                .map(|(id, node)| node_json(id, node))
                .collect();
            json!({
                "id": id,
                "name": scene.name(),
                "resolution_scale": graph.resolution_scale(),
                "nodes": nodes,
                "wires": graph.graph().wires(),
            })
        })
        .collect();
    // The copies and the authored tables: what the authored scenes place.
    let entries: Vec<serde_json::Value> = document
        .copies_and_tables()
        .map(|(id, scene)| {
            json!({
                "id": id,
                "name": scene.name(),
                "origin": scene.origin(),
                "source": scene.copy_source(),
                "table": scene.table(),
            })
        })
        .collect();
    json!({
        "scenes": scenes,
        "entries": entries,
        "shown_scene": node_graph.shown_scene(document),
        "previewed_ui_node": node_graph.rendered_ui_node(document),
        "selection": match node_graph.selection(document) {
            ViewSelection::Canvas(selection) => json!(selection.nodes),
            ViewSelection::Grid(selected) => json!(selected),
        },
    })
}

fn node_json(id: NodeId, node: &Node<ProjectedNode>) -> serde_json::Value {
    // A Value's value, an Input's default: the value set on its own input.
    let own_value = || {
        node.payload
            .input_values()
            .own_value()
            .map(|(value, _)| value.into_owned())
    };
    let payload = match node.payload.node.kind().to_stored() {
        StoredKind::Placement(Placed::Scene(scene, _)) => json!({ "scene": scene }),
        StoredKind::Placement(Placed::Rule(entry)) => json!({ "rule": entry }),
        StoredKind::TableOfParticles(table) => json!({ "table_of_particles": table.table_use }),
        StoredKind::Input(input) => json!({
            "input": input.id,
            "label": input.label,
            "default": own_value(),
            "editing_spec": input.editing_spec,
        }),
        StoredKind::InheritedInput(input) => json!({ "inherited_input": input.role }),
        StoredKind::Output(output) => json!({ "output": output.id, "label": output.label }),
        StoredKind::Value(value) => json!({
            "value": own_value(),
            "label": value.label,
            "editing_spec": value.editing_spec,
        }),
        StoredKind::Placement(Placed::Inline(InlineScene::Expression(expression))) => json!({
            "code": expression.code(),
            "returns": expression.returns(),
        }),
        StoredKind::Placement(Placed::Inline(InlineScene::AudioLevels(bands))) => {
            json!({ "bands": bands.bands() })
        }
    };
    // By slot name; a value whose input is gone shows its input id.
    let slot_values: serde_json::Map<String, serde_json::Value> = node
        .payload
        .node
        .slot_values()
        .iter()
        .map(|(input, value)| {
            let name = node
                .payload
                .derived()
                .scene_input(*input)
                .map_or_else(|| input.0.to_string(), |slot| slot.contract.id.to_string());
            (name, json!(value))
        })
        .collect();
    json!({
        "id": id,
        "pos": node.pos,
        "payload": payload,
        "slot_values": slot_values,
        "split_pins": node.payload.node.split_pins(),
        "enabled": node.payload.node.enabled(),
        "filter": node.payload.node.filter(),
        "quality": node.payload.node.quality(),
    })
}

impl StaticRisk for Dump {
    const RISK: Risk = Risk::ReadOnly;
}
