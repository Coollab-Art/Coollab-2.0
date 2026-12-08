use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::debug_options::{find_option, label};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{DebugOption, DebugOptionKind, Result, user_error};

/// Switch a debug option on or off, or set one taking one of several values
/// to one of them. It ends up as `value` whatever it was before, and stays
/// that way after a restart. `debug_options.list` names every option, says
/// what it does and the values a choice takes.
#[derive(Deserialize, JsonSchema)]
pub struct Set {
    /// A debug option's id, such as `preview.log_recompiles`.
    pub id: String,
    pub value: OptionValue,
}

/// What [`Set`] sets an option to: on or off, or a choice's value by name.
#[derive(Clone, PartialEq, Eq, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum OptionValue {
    On(bool),
    Choice(String),
}

impl Command for Set {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let option = find_option(&self.id)?;
        match (option.kind, self.value) {
            (DebugOptionKind::Choice(_), OptionValue::Choice(name)) => option.set_choice(&name)?,
            (DebugOptionKind::Toggle | DebugOptionKind::Window, OptionValue::On(on)) => {
                option.set(on)
            }
            (_, value) => return Err(mismatch(option, &value)),
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        let option = match find_option(&self.id) {
            Ok(option) => option,
            Err(error) => return Availability::from(&error),
        };
        match (option.kind, &self.value) {
            (DebugOptionKind::Choice(choices), OptionValue::Choice(name))
                if !choices.contains(&name.as_str()) =>
            {
                Availability::unavailable(format!(
                    "`{}` takes one of {}, not `{name}`",
                    self.id,
                    choices.join(", ")
                ))
            }
            (DebugOptionKind::Choice(_), OptionValue::Choice(_))
            | (DebugOptionKind::Toggle | DebugOptionKind::Window, OptionValue::On(_)) => {
                Availability::Available
            }
            (_, value) => Availability::unavailable(mismatch(option, value).to_string()),
        }
    }

    fn display_name(&self) -> String {
        let option = find_option(&self.id).ok();
        let name = option.map_or_else(|| self.id.clone(), label);
        match &self.value {
            OptionValue::On(on) => {
                let verb = if *on { "Enable" } else { "Disable" };
                match option {
                    Some(option) if option.is_on() == *on => {
                        let state = if *on { "on" } else { "off" };
                        format!("{verb} {name} (already {state})")
                    }
                    Some(_) | None => format!("{verb} {name}"),
                }
            }
            OptionValue::Choice(choice) => {
                match option.and_then(DebugOption::choice) {
                    Some(current) if current == choice => format!("Set {name} to {choice} (already)"),
                    Some(_) | None => format!("Set {name} to {choice}"),
                }
            }
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Set {
    const RISK: Risk = Risk::NonDestructive;
}

/// `value` given to `option`, which takes the other kind of value.
fn mismatch(option: &DebugOption, value: &OptionValue) -> utils::Error {
    match option.kind {
        DebugOptionKind::Choice(choices) => user_error!(
            "`{}` takes one of {}, not {value:?}",
            option.id,
            choices.join(", ")
        ),
        DebugOptionKind::Toggle | DebugOptionKind::Window => {
            user_error!("`{}` takes true or false, not {value:?}", option.id)
        }
    }
}
