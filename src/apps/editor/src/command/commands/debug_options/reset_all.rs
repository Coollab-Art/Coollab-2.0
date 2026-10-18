use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::debug_options::{all_options, switch_all_off};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Switch every debug option off, and keep them off after a restart.
#[derive(Default, Deserialize, JsonSchema)]
pub struct ResetAll;

impl Command for ResetAll {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        switch_all_off();
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        if all_options().any(|option| option.is_on()) {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: "no debug option is on".to_owned(),
            }
        }
    }

    fn display_name(&self) -> String {
        "Reset all debug options".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ResetAll {
    const RISK: Risk = Risk::NonDestructive;
}
