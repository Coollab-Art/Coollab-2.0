use super::quit::already_quitting;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::quit::Quit;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// `process.quit`, once the work quitting would lose - an export still being
/// written - is done. The window stays up meanwhile, showing what it waits
/// for; with nothing to wait for, it quits at once.
#[derive(Default, Deserialize, JsonSchema)]
pub struct QuitWhenDone;

impl Command for QuitWhenDone {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        *ctx.quit = Quit::WhenDone;
        ctx.quit.update(ctx.tasks);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        already_quitting(ctx)
    }

    fn display_name(&self) -> String {
        "Quit Coollab once what is running is done".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// The document is not saved yet: quitting loses it.
impl StaticRisk for QuitWhenDone {
    const RISK: Risk = Risk::Destructive;
}
