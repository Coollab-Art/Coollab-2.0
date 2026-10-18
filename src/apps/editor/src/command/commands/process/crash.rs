use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Crashes the editor on purpose, with a panic: to try what a crash leaves,
/// the panic in the log and the prompt to report it at the next launch.
/// Everything not saved is lost.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Crash;

impl Command for Crash {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // The one deliberate panic: a crash is what this command is for.
        #[allow(clippy::panic)]
        {
            panic!("a pretend crash, from the Debug menu, to try how crashes are reported");
        }
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Crash the editor".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Loses whatever is not saved.
impl StaticRisk for Crash {
    const RISK: Risk = Risk::Destructive;
}
