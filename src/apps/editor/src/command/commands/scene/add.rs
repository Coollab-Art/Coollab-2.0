use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NewScene, new_scene_id};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add an empty scene of a kind after the others - a node graph, or a
/// particle scene - and show it. Answers with its id.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub kind: NewScene,
}

impl Command for Add {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let id = new_scene_id()?;
        let taken: Vec<&str> = ctx
            .document
            .authored_scenes()
            .map(|(_, scene, _)| scene.name())
            .collect();
        let name = (1..)
            .map(|number| format!("Scene {number}"))
            .find(|name| !taken.contains(&name.as_str()))
            .unwrap_or_default(); // An endless range always finds one.
        ctx.apply(Edit::AddScene {
            id,
            name,
            kind: self.kind,
        })?;
        ctx.node_graph.show_scene(id);
        Ok(CommandOutput::Json(serde_json::json!({ "scene": id })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        match self.kind {
            NewScene::Graph => "Add a node graph scene".to_owned(),
            NewScene::Particles { .. } => "Add a particle scene".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Add {
    const RISK: Risk = Risk::Undoable;
}
