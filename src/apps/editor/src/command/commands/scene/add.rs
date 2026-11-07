use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, new_scene_id};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add an empty scene after the others, and show it. Answers with its id.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Add;

impl Command for Add {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let id = new_scene_id()?;
        let taken: Vec<&str> = ctx
            .document
            .graph_scenes()
            .map(|(_, scene, _)| scene.name())
            .collect();
        let name = (1..)
            .map(|number| format!("Scene {number}"))
            .find(|name| !taken.contains(&name.as_str()))
            .unwrap_or_default(); // An endless range always finds one.
        ctx.apply(Edit::AddScene { id, name })?;
        ctx.node_graph.show_scene(id);
        Ok(CommandOutput::Json(serde_json::json!({ "scene": id })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Add a scene".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Add {
    const RISK: Risk = Risk::Undoable;
}
