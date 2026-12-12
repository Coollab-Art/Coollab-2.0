use super::require_mapping;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, MappingId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Remove a controller mapping: its control no longer drives the value.
#[derive(Hash, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Remove {
    pub mapping: MappingId,
}

impl Command for Remove {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::RemoveControllerMapping(self.mapping))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_mapping(ctx, self.mapping)
    }

    fn display_name(&self) -> String {
        "Remove the controller mapping".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Remove {
    const RISK: Risk = Risk::Undoable;
}
