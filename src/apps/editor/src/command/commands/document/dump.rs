use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use crate::document::AuthoredNode;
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
        let nodes: Vec<serde_json::Value> = ctx
            .document
            .graph()
            .nodes()
            .map(|(id, node)| {
                let payload = match node.payload.authored() {
                    AuthoredNode::Classical(classical) => {
                        json!({ "definition": classical.definition })
                    }
                    AuthoredNode::Switcher(switcher) => json!({
                        "switcher": {
                            "active_index": switcher.active_index,
                            "cards": switcher.cards.iter().map(|card| &card.definition).collect::<Vec<_>>(),
                            "transition": switcher.transition,
                        }
                    }),
                };
                json!({ "id": id, "pos": node.pos, "payload": payload })
            })
            .collect();
        Ok(CommandOutput::Json(json!({
            "nodes": nodes,
            "wires": ctx.document.graph().wires(),
            "preview_root": ctx.node_graph.preview_root(ctx.document),
            "selection": ctx.node_graph.canvas.selection().nodes,
        }))
        .into())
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

impl StaticMutates for Dump {
    const MUTATES: Mutates = Mutates::Nothing;
}
