use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::feedback::Draft;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Opens the feedback dialog on this draft, for the user to read, change
/// and send themselves. View state only.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Open {
    #[serde(flatten)]
    pub draft: Draft,
}

impl Command for Open {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.feedback.dialog.open(self.draft);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Send feedback or report a bug...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Open {
    const RISK: Risk = Risk::NonDestructive;
}
