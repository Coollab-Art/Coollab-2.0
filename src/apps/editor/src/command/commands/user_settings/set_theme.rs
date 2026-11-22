use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::settings::UserSettings;
use crate::theme::Theme;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Switch the editor to the dark or the light theme. A user setting.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTheme {
    /// `None` switches to the other one.
    #[serde(default)]
    pub theme: Option<Theme>,
}

impl Command for SetTheme {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let theme = self.theme.unwrap_or(match ctx.settings.theme() {
            Theme::Dark => Theme::Light,
            Theme::Light => Theme::Dark,
        });
        let settings = UserSettings {
            theme: Some(theme),
            ..ctx.settings.user.clone()
        };
        ctx.settings.set::<UserSettings>(settings)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        match self.theme {
            Some(Theme::Dark) => "Use the dark theme".to_owned(),
            Some(Theme::Light) => "Use the light theme".to_owned(),
            None => "Switch between the dark and the light theme".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetTheme {
    const RISK: Risk = Risk::NonDestructive;
}
