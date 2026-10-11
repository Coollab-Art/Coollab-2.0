use crate::command::commands::render;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandId, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Export the preview with the image export settings - what the dialog shows,
/// whether or not it is open - as `render.export_image` does, so never over
/// an existing file. Closes the dialog once the export has started.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Export;

impl Export {
    fn export(ctx: &CommandContext) -> render::ExportImage {
        let settings = &ctx.image_export_dialog.settings;
        render::ExportImage {
            path: settings.path.clone(),
            size: settings.size.into(),
        }
    }
}

impl Command for Export {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let export = Box::new(Self::export(ctx));
        super::run(ctx, export)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::availability(ctx, Some(super::ExportAndOverwrite::ID))
    }

    fn display_name(&self) -> String {
        "Export an image with the last settings".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Export {
    const RISK: Risk = Risk::NonDestructive;
}
