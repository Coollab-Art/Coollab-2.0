use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::quit::Quit as QuitState;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Quit the editor, as closing its window does: background work that can be
/// stopped is, and work that must end first (a save) finishes after the
/// window has gone. If quitting would lose something - an export still being
/// written - the user is asked first; `process.quit_anyway` quits without
/// asking, `process.quit_when_done` once that work is done.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Quit;

impl Command for Quit {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let plan = ctx.tasks.tasks_to_handle_before_quitting();
        if plan.ask.is_empty() {
            ctx.quit.finish(ctx.tasks, plan.cancel);
        } else {
            *ctx.quit = QuitState::Asking;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        already_quitting(ctx)
    }

    fn display_name(&self) -> String {
        "Quit Coollab".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// The document is not saved yet: quitting loses it.
impl StaticRisk for Quit {
    const RISK: Risk = Risk::Destructive;
}

pub(super) fn already_quitting(ctx: &CommandContext) -> Availability {
    if ctx.quit.is_finishing() {
        Availability::Unavailable {
            reason: "the editor is already quitting".to_owned(),
        }
    } else {
        Availability::Available
    }
}
