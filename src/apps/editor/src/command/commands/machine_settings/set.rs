use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::settings::{MachineSettings, with_setting};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Change one of the machine settings. They stay on this computer, even when the user's settings follow them elsewhere. `machine_settings.list` names them; a `null` value puts one
/// back to its default.
#[derive(Deserialize, JsonSchema)]
pub struct Set {
    pub id: String,
    pub value: serde_json::Value,
}

impl Command for Set {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let settings = with_setting(&ctx.settings.machine, &self.id, self.value)?;
        ctx.settings.set::<MachineSettings>(settings)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match with_setting(&ctx.settings.machine, &self.id, self.value.clone()) {
            Ok(_) => Availability::Available,
            Err(error) => Availability::Unavailable {
                reason: error.to_string(),
            },
        }
    }

    fn display_name(&self) -> String {
        format!("Set {}", self.id.replace('_', " "))
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Set {
    const RISK: Risk = Risk::NonDestructive;
}
