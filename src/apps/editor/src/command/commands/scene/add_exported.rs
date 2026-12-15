use crate::command::commands::{ArchetypeParts, add_portable_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneFile, new_scene_id};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use utils::Result;

/// Add a scene from its exported form - what `scene.import` reads from a
/// `.coollab-scene` file - and show it. Every node and scene gets a fresh id,
/// so one scene can be added twice; a library copy the project already holds
/// is shared. Answers with the new scene's id.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddExported {
    #[schemars(with = "serde_json::Value")]
    pub scene: SceneFile,
}

impl Command for AddExported {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let file = self.scene;
        let scene = new_scene_id()?;
        ctx.apply(Edit::AddScene {
            id: scene,
            name: file.name,
            spec: file.spec,
            metadata: file.metadata,
        })?;
        if !file.resolution_scale.is_one() {
            ctx.apply(Edit::SetSceneResolutionScale {
                scene,
                scale: file.resolution_scale,
            })?;
        }
        add_portable_nodes(
            ctx,
            file.nodes,
            scene,
            egui::Vec2::ZERO,
            ArchetypeParts::Keep,
            &BTreeMap::new(),
            &BTreeSet::new(),
        )?;
        ctx.node_graph.show_scene(scene);
        Ok(CommandOutput::Json(serde_json::json!({ "scene": scene })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        format!("Add the scene {}", self.scene.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddExported {
    const RISK: Risk = Risk::Undoable;
}
