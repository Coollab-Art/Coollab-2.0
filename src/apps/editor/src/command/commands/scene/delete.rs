use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Delete a scene and everything in it. Undo brings it back whole. The last
/// node graph or particle scene can't be deleted: there would be nowhere to
/// place a node.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    pub scene: SceneId,
}

impl Command for Delete {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::RemoveScene(self.scene))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.scene_graph(self.scene).is_some() && ctx.document.authored_scene_count() < 2
        {
            return Availability::Unavailable {
                reason: "a project keeps at least one node graph or particle scene".to_owned(),
            };
        }
        super::require_scene(ctx, self.scene)
    }

    fn display_name(&self) -> String {
        "Delete the scene".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Delete {
    const RISK: Risk = Risk::Undoable;
}
