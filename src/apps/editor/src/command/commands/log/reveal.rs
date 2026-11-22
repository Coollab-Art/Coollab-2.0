use super::{log_session, require_log};
use crate::command::commands::show_in_file_manager::ShowInFileManager;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Shows the session's log file in the system's file manager.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Reveal;

impl Command for Reveal {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let log = log_session(ctx)?;
        let handle = ctx.tasks.spawn(ShowInFileManager {
            file: log.file.clone(),
            subject: "the log file".to_owned(),
            fix: "open the folder yourself; `process.status` names it".to_owned(),
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_log(ctx)
    }

    fn display_name(&self) -> String {
        "Show the log file".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Reveal {
    const RISK: Risk = Risk::NonDestructive;
}
