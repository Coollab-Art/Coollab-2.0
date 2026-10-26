use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Rename a scene. Its id stays: what refers to the scene keeps finding it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rename {
    pub scene: SceneId,
    pub name: String,
}

impl Command for Rename {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::RenameScene {
            id: self.scene,
            name: self.name,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.name.trim().is_empty() {
            return Availability::Unavailable {
                reason: "a scene needs a name".to_owned(),
            };
        }
        super::require_scene(ctx, self.scene)
    }

    fn display_name(&self) -> String {
        format!("Rename the scene to {}", self.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Rename {
    const RISK: Risk = Risk::Undoable;
}
