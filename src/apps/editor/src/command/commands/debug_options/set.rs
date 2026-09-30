use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use crate::debug_options::{find_option, label};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Switch a debug option on or off. It ends up as `value` whatever it was
/// before, and stays that way after a restart. `debug_options.list` names
/// every option and says what it does.
#[derive(Deserialize, JsonSchema)]
pub struct Set {
    /// A debug option's id, such as `preview.log_recompiles`.
    pub id: String,
    pub value: bool,
}

impl Command for Set {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        find_option(&self.id)?.set(self.value);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        match find_option(&self.id) {
            Ok(_) => Availability::Available,
            Err(error) => Availability::Unavailable {
                reason: error.to_string(),
            },
        }
    }

    fn display_name(&self) -> String {
        let verb = if self.value { "Enable" } else { "Disable" };
        match find_option(&self.id) {
            Ok(option) if option.is_on() == self.value => {
                let state = if self.value { "on" } else { "off" };
                format!("{verb} {} (already {state})", label(option))
            }
            Ok(option) => format!("{verb} {}", label(option)),
            Err(_) => format!("{verb} {}", self.id),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Set {
    const MUTATES: Mutates = Mutates::EditorState;
}
