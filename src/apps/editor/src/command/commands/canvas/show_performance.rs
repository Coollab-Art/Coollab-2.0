use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::settings::UserSettings;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Show or hide, on each node, what it costs the preview: its typical time,
/// and its share of the time a frame has on the display. A user setting.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowPerformance {
    /// `None` toggles it.
    #[serde(default)]
    pub shown: Option<bool>,
}

impl Command for ShowPerformance {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let shown = self.shown.unwrap_or(!ctx.settings.show_performance());
        let settings = UserSettings {
            show_performance: Some(shown),
            ..ctx.settings.user.clone()
        };
        ctx.settings.set::<UserSettings>(settings)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        match self.shown {
            Some(true) => "Show what each node costs".to_owned(),
            Some(false) => "Hide what each node costs".to_owned(),
            None => "Show or hide what each node costs".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ShowPerformance {
    const RISK: Risk = Risk::NonDestructive;
}
