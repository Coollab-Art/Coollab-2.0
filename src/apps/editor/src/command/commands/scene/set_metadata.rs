use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use scene_format::EntryMetadata;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set what tells the user what a scene is for: its categories (the group
/// boxes of the nodes menu it sits in), its keywords (other words a search
/// finds it by) and its description.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetMetadata {
    pub scene: SceneId,
    #[schemars(with = "serde_json::Value")]
    pub metadata: EntryMetadata,
}

impl Command for SetMetadata {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetMetadata {
            scene: self.scene,
            metadata: self.metadata,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_scene(ctx, self.scene)
    }

    fn display_name(&self) -> String {
        "Set the scene's categories and keywords".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetMetadata {
    const RISK: Risk = Risk::Undoable;
}
