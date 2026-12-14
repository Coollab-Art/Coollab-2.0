use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::debug_options::{find_option, label};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{DebugOptionValue, Result};

/// Switch a debug option on or off, or set one taking one of several values
/// to one of them. It ends up as `value` whatever it was before, and stays
/// that way after a restart. `debug_options.list` names every option, says
/// what it does and the values a choice takes.
#[derive(Deserialize, JsonSchema)]
pub struct Set {
    /// A debug option's id, such as `preview.log_recompiles`.
    pub id: String,
    /// `true` or `false` for a toggle or a window, a value's name for a choice.
    pub value: DebugOptionValue,
}

impl Set {
    /// Switches the toggle or the window `id` on or off.
    pub fn switch(id: &str, on: bool) -> Self {
        Self {
            id: id.to_owned(),
            value: DebugOptionValue::Switch(on),
        }
    }
}

impl Command for Set {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        find_option(&self.id)?.set_value(&self.value)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::from(&find_option(&self.id).and_then(|option| option.verify(&self.value)))
    }

    fn display_name(&self) -> String {
        let option = find_option(&self.id).ok();
        let name = option.map_or_else(|| self.id.clone(), label);
        let already = option.is_some_and(|option| option.value() == self.value);
        let named = match &self.value {
            DebugOptionValue::Switch(true) => format!("Enable {name}"),
            DebugOptionValue::Switch(false) => format!("Disable {name}"),
            DebugOptionValue::Choice(choice) => format!("Set {name} to {choice}"),
        };
        match (already, &self.value) {
            (false, _) => named,
            (true, DebugOptionValue::Switch(_)) => format!("{named} (already {})", self.value),
            (true, DebugOptionValue::Choice(_)) => format!("{named} (already)"),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Set {
    const RISK: Risk = Risk::NonDestructive;
}
