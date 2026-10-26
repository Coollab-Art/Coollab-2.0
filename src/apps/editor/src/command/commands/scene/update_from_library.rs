use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Replace the project's copy of a library entry with the library's version
/// of it, for every node using it. A project never takes a library change by
/// itself: this is how it does.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateFromLibrary {
    /// The copy, as a node's `scene` names it.
    pub scene: SceneId,
}

impl Command for UpdateFromLibrary {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        super::update_from_library(ctx, self.scene)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let catalog = ctx.document.catalog();
        match catalog.copy(self.scene) {
            Some(copy) if copy.update_in(ctx.library).is_some() => Availability::Available,
            Some(copy) => Availability::Unavailable {
                reason: format!("the library has no other version of {}", copy.name),
            },
            None => Availability::Unavailable {
                reason: format!("scene {} is not a library copy of the project", self.scene),
            },
        }
    }

    fn display_name(&self) -> String {
        "Update from the library".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UpdateFromLibrary {
    const RISK: Risk = Risk::Undoable;
}
