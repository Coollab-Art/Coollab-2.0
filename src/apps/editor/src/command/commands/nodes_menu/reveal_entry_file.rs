use crate::command::commands::Placing;
use crate::command::commands::reveal_file::RevealFile;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::placeable;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Shows the file an entry of the nodes menu was read from in the system's
/// file manager: a library file, or the user's file a project's copy
/// follows.
#[derive(Deserialize, JsonSchema)]
pub struct RevealEntryFile {
    pub placing: Placing,
}

impl Command for RevealEntryFile {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let file = placeable::file_of(ctx.document, ctx.library, &self.placing)
            .with_context(|| format!("{} was read from no file", self.placing.name()))?;
        let handle = ctx.tasks.spawn(RevealFile {
            file,
            subject: format!("the file of {}", self.placing.name()),
            fix: "open its folder yourself".to_owned(),
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match placeable::file_of(ctx.document, ctx.library, &self.placing) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: format!("{} was read from no file", self.placing.name()),
            },
        }
    }

    fn display_name(&self) -> String {
        format!("Show the file of {}", self.placing.name())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RevealEntryFile {
    const RISK: Risk = Risk::NonDestructive;
}
