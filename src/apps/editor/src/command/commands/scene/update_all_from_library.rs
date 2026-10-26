use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Update every library copy of the project that the library has another
/// version of: what to run after editing node files. One undo step.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateAllFromLibrary;

impl Command for UpdateAllFromLibrary {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        for scene in outdated(ctx) {
            super::update_from_library(ctx, scene)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if outdated(ctx).is_empty() {
            Availability::Unavailable {
                reason: "every library copy is the library's version".to_owned(),
            }
        } else {
            Availability::Available
        }
    }

    fn display_name(&self) -> String {
        "Update every node from the library".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UpdateAllFromLibrary {
    const RISK: Risk = Risk::Undoable;
}

fn outdated(ctx: &CommandContext) -> Vec<SceneId> {
    ctx.document
        .copies()
        .filter(|(_, copy)| copy.update_in(ctx.library).is_some())
        .map(|(id, _)| id)
        .collect()
}
