use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredNode, Document, GraphNode, NodeId};
use crate::node_graph::NodeGraphState;
use egui_noodle::Node;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// The whole document as JSON: every node with its id, definition and
/// position, every wire, and which node the preview shows. What a driver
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

/// The whole document as JSON: what `document.dump` answers, and the
/// project a bug report sends.
pub fn document_json(document: &Document, node_graph: &NodeGraphState) -> serde_json::Value {
    let scenes: Vec<serde_json::Value> = document
        .graph_scenes()
        .map(|(id, scene, graph)| {
            let nodes: Vec<serde_json::Value> = graph
                .graph()
                .nodes()
                .map(|(id, node)| node_json(id, node))
                .collect();
            json!({
                "id": id,
                "name": scene.name(),
                "nodes": nodes,
                "wires": graph.graph().wires(),
            })
        })
        .collect();
    let file_scenes: Vec<serde_json::Value> = document
        .file_scenes()
        .map(|(id, scene)| {
            json!({
                "id": id,
                "name": scene.name(),
                "origin": scene.origin(),
                "content": scene.content(),
                "files": scene.files(),
            })
        })
        .collect();
    json!({
        "scenes": scenes,
        "file_scenes": file_scenes,
        "shown_scene": node_graph.shown_scene(document),
        "preview_root": node_graph.preview_root(document),
        "selection": node_graph.canvas.selection().nodes,
    })
}

fn node_json(id: NodeId, node: &Node<GraphNode>) -> serde_json::Value {
    let payload = match node.payload.authored() {
        AuthoredNode::Scene(node) => json!({ "scene": node.scene }),
        AuthoredNode::Switcher(switcher) => json!({
            "switcher": {
                "cards": switcher.scenes(),
                "transition": switcher.transition,
            }
        }),
    };
    // By pin name; a value whose pin is gone shows its input id.
    let pin_values: serde_json::Map<String, serde_json::Value> = node
        .payload
        .pin_values()
        .iter()
        .map(|(input, value)| {
            let name = node
                .payload
                .input_pin(*input)
                .map_or_else(|| input.0.to_string(), |pin| pin.name().to_owned());
            (name, json!(value))
        })
        .collect();
    json!({ "id": id, "pos": node.pos, "payload": payload, "pin_values": pin_values })
}

impl StaticRisk for Dump {
    const RISK: Risk = Risk::ReadOnly;
}
