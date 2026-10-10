use crate::command::commands::preview;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// `image_export_dialog.export`, replacing the file at the settings' path if
/// there is one, as `preview.replace_image` does. Closes the dialog once the
/// export has started.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Replace;

impl Replace {
    fn replace(ctx: &CommandContext) -> preview::ReplaceImage {
        let settings = &ctx.image_export_dialog.settings;
        preview::ReplaceImage {
            path: settings.path.clone(),
            size: settings.size.into(),
        }
    }
}

impl Command for Replace {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let replace = Box::new(Self::replace(ctx));
        super::run(ctx, replace)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::availability(ctx, None)
    }

    fn display_name(&self) -> String {
        "Export an image with the last settings, replacing the file".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Replace {
    const RISK: Risk = Risk::Destructive;
}
