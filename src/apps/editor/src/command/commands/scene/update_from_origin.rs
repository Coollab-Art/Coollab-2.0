use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Bring a scene to the newer version of what it came from - the library's
/// entry, or the file it was imported from - for every node using it. A
/// project never takes such a change by itself, unless the scene follows its
/// origin: this is how it does.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateFromOrigin {
    /// As a node's `scene` names it.
    pub scene: SceneId,
}

impl Command for UpdateFromOrigin {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        super::update_from_origin(ctx, self.scene)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.origins.updates.contains_key(&self.scene) {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: format!(
                    "scene {} is the newest version of what it came from",
                    self.scene
                ),
            }
        }
    }

    fn display_name(&self) -> String {
        "Update to the newer version".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UpdateFromOrigin {
    const RISK: Risk = Risk::Undoable;
}
