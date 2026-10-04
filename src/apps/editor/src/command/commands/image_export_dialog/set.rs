use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::{ImageSize, Result};

/// Change the image export settings - what the export dialog shows, and what
/// `image_export_dialog.export` uses. Only the fields given change. Works
/// with the dialog closed: the next one to open shows the new settings.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Set {
    /// In pixels.
    #[serde(default)]
    pub width: Option<u32>,
    /// In pixels.
    #[serde(default)]
    pub height: Option<u32>,
    /// Where the PNG is written.
    #[serde(default)]
    pub path: Option<PathBuf>,
}

impl Command for Set {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let settings = &mut ctx.image_export_dialog.settings;
        settings.size = ImageSize::new(
            self.width.unwrap_or(settings.size.width()),
            self.height.unwrap_or(settings.size.height()),
        )
        .map_err(|error| {
            format!("{error} - an exported image needs at least one pixel each way")
        })?;
        if let Some(path) = self.path {
            settings.path = path;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Set the image export settings".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Set {
    const RISK: Risk = Risk::NonDestructive;
}
