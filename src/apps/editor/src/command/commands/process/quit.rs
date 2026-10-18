use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::quit::Quit as QuitState;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Quit the editor, as closing its window does: background work that can be
/// stopped is, and work that must end first (a save) finishes after the
/// window has gone. If quitting would lose something - an export still being
/// written - the user is asked first, and the answer lists what would be
/// lost (`quitting: false`): then `process.quit_when_done` quits once that
/// work is done, and `process.quit_anyway` quits at once, losing it. How an
/// agent uses the answer: `204-Error Reporting.md`.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Quit;

impl Command for Quit {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let plan = ctx.tasks.tasks_to_handle_before_quitting();
        if plan.ask.is_empty() {
            ctx.quit.finish(ctx.tasks, plan.cancel);
            return Ok(CommandOutput::Json(json!({ "quitting": true })).into());
        }
        *ctx.quit = QuitState::Asking;
        let would_lose: Vec<_> = plan
            .ask
            .iter()
            .map(|(task, what)| json!({ "task": task.0, "what": what }))
            .collect();
        Ok(CommandOutput::Json(json!({
            "quitting": false,
            "would_lose": would_lose,
        }))
        .into())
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
