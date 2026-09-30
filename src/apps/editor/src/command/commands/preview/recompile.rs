use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Compile the preview again, although nothing it depends on changed. If a
/// stale preview comes right after this, what it depends on is missing from
/// the key that decides when to recompile.
#[derive(Deserialize, JsonSchema)]
pub struct Recompile;

impl Command for Recompile {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.recompile_requested = true;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Recompile the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Recompile {
    const MUTATES: Mutates = Mutates::EditorState;
}
