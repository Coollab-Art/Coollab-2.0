use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{
    Document, EntryInProject, GraphSource, NodeId, ProjectedNode, SceneId, StoredKind,
    SwitcherSource,
};
use crate::node_graph::{NodeGraphState, ViewSelection};
use coollab_formats::{AuthoredSceneKind, InlineScene, Placing};
use egui_noodle::Node;
use scene_format::Placed;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// The whole document as JSON: every scene in the scene bar's order - a graph's UiNodes, each
/// with its id, the scene it places and its position, and its wires; a Switcher's grid - and
/// which UiNode the preview shows. What a driver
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
    let scenes: Vec<serde_json::Value> = (document.authored_scenes())
        .map(|(id, scene)| scene_json(id, scene))
        .collect();
    // The entries that are no authored scene.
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
        StoredKind::Placement(placed) => placed_json(&placed),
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

/// What `placed` places: a scene, a rule, or what an inline scene holds.
fn placed_json(placed: &Placing) -> serde_json::Value {
    match placed {
        Placed::Scene(scene, _) => json!({ "scene": scene }),
        Placed::Rule(entry) => json!({ "rule": entry }),
        Placed::Inline(InlineScene::Expression(expression)) => json!({
            "code": expression.code(),
            "returns": expression.returns(),
        }),
        Placed::Inline(InlineScene::AudioLevels(bands)) => json!({ "bands": bands.bands() }),
    }
}

/// The authored scene `id`: its kind, and what it holds - a graph's UiNodes and wires, a
/// Switcher's grid.
fn scene_json(id: SceneId, scene: &EntryInProject) -> serde_json::Value {
    let mut json = match (scene.graph_source(), scene.switcher_source()) {
        (Some(graph), _) => graph_json(graph),
        (None, Some(switcher)) => switcher_json(switcher),
        (None, None) => json!({}),
    };
    json["id"] = json!(id);
    json["name"] = json!(scene.name());
    json["kind"] = json!(scene.authored_kind().map(AuthoredSceneKind::label));
    json
}

/// What `graph` holds: its UiNodes and its wires.
fn graph_json(graph: &GraphSource) -> serde_json::Value {
    let nodes: Vec<serde_json::Value> = graph
        .nodes()
        .map(|(id, node)| node_json(id, node))
        .collect();
    json!({
        "resolution_scale": graph.resolution_scale(),
        "nodes": nodes,
        "wires": graph.graph().wires(),
    })
}

/// What `switcher` holds: its columns, its layers bottom first, each with what it nests (its
/// transition, its blend), and its clips, each with its cell.
fn switcher_json(switcher: &SwitcherSource) -> serde_json::Value {
    let layers: Vec<serde_json::Value> = (switcher.stacked_layers().into_iter())
        .map(|(id, layer)| {
            let nested: serde_json::Map<String, serde_json::Value> = (layer.nested.iter())
                .map(|(input, nested)| (input.to_string(), placed_json(&nested.placement.placed)))
                .collect();
            json!({ "id": id, "name": layer.name, "nested": nested })
        })
        .collect();
    let clips: Vec<serde_json::Value> = (switcher.clips().iter())
        .map(|(id, clip)| {
            json!({
                "id": id,
                "cell": clip.cell,
                "placed": placed_json(&clip.placement.placed),
                "while_hidden": clip.while_hidden,
            })
        })
        .collect();
    json!({
        "columns": switcher.settings().columns,
        "layers": layers,
        "clips": clips,
    })
}

impl StaticRisk for Dump {
    const RISK: Risk = Risk::ReadOnly;
}
