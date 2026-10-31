use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Whether a scene takes the newer version of what it came from - the
/// library's entry, or the file it was imported from - as soon as there is
/// one, rather than offering it: for an image being painted, or an ISF being
/// written, seen live.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetFollowsOrigin {
    pub scene: SceneId,
    pub follows: bool,
}

impl Command for SetFollowsOrigin {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetFollowsOrigin {
            scene: self.scene,
            follows: self.follows,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.document.tags(self.scene) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: format!("scene {} is no longer in the project", self.scene),
            },
        }
    }

    fn display_name(&self) -> String {
        match self.follows {
            true => "Follow what it came from".to_owned(),
            false => "Stop following what it came from".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetFollowsOrigin {
    const RISK: Risk = Risk::Undoable;
}
