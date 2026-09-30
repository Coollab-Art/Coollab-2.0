use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Mutates, StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Closes the undo entry a stream of coalescing commands is merging into,
/// once a drag is released, an arrow key let go, later a slider released: the
/// next command with this key starts a new entry. A command rather than a
/// direct call because widgets have no history, by design - and an external
/// driver of a slider needs a way to say "done" too.
#[derive(Deserialize, JsonSchema)]
pub struct EndEntry {
    pub key: CoalesceKey,
}

impl Command for EndEntry {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.break_coalescing(&self.key);
        Ok(CommandOutput::Nothing.into())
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

impl StaticMutates for EndEntry {
    const MUTATES: Mutates = Mutates::EditorState;
}
