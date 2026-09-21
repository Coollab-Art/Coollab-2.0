use schemars::JsonSchema;
use serde::Deserialize;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandContext, CommandOutput,
};
use utils::Result;

/// The edit-done signal for a stream of coalescing commands: a drag released,
/// an arrow key let go, later a slider released. The next command with this
/// key starts a new undo entry instead of merging. A command rather than a
/// direct call because widgets have no history, by design - and an external
/// driver of a slider needs a way to say "done" too.
#[derive(Deserialize, JsonSchema)]
pub struct EndEdit {
    pub key: CoalesceKey,
}

impl Command for EndEdit {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput> {
        ctx.break_coalescing(&self.key);
        Ok(CommandOutput::Nothing)
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "End the edit".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}
