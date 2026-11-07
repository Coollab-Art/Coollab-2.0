use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Update every scene of the project whose origin - the library, or the file
/// it was imported from - holds a newer version: what to run after editing
/// library files. One undo step.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateAllFromOrigin;

impl Command for UpdateAllFromOrigin {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let outdated: Vec<_> = ctx.origins.updates.keys().copied().collect();
        for scene in outdated {
            super::update_from_origin(ctx, scene)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.origins.updates.is_empty() {
            Availability::Unavailable {
                reason: "every scene is the newest version of what it came from".to_owned(),
            }
        } else {
            Availability::Available
        }
    }

    fn display_name(&self) -> String {
        "Update every node".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UpdateAllFromOrigin {
    const RISK: Risk = Risk::Undoable;
}
