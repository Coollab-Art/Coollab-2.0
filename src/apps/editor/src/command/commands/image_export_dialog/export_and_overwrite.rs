use crate::command::commands::render;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// `image_export_dialog.export`, overwriting the file at the settings' path
/// if there is one, as `render.export_image_and_overwrite` does. Closes the dialog once the
/// export has started.
#[derive(Default, Deserialize, JsonSchema)]
pub struct ExportAndOverwrite;

impl ExportAndOverwrite {
    fn export(ctx: &CommandContext) -> render::ExportImageAndOverwrite {
        let settings = &ctx.image_export_dialog.settings;
        render::ExportImageAndOverwrite {
            path: settings.path.clone(),
            size: settings.size.into(),
        }
    }
}

impl Command for ExportAndOverwrite {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let export = Box::new(Self::export(ctx));
        super::run(ctx, export)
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

impl StaticRisk for ExportAndOverwrite {
    const RISK: Risk = Risk::Destructive;
}
