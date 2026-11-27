use crate::command::commands::require_scene;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::project::PlaceAt;
#[cfg(not(target_arch = "wasm32"))]
use runtime::operations::image_file_extensions;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick files - images, ISFs - with the OS file picker, and import them: see `project.import`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportDialog {
    /// The files the picker offers.
    #[serde(default)]
    pub offers: OfferedFiles,
    /// Where to place a node for each imported scene; none placed without it.
    #[serde(default)]
    pub place_at: Option<PlaceAt>,
}

/// The files the picker offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub enum OfferedFiles {
    /// Every file: what it cannot import, it skips.
    #[default]
    Any,
    /// Only the image files Coollab decodes.
    Images,
}

impl Command for ImportDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let dialog = match self.offers {
            OfferedFiles::Any => rfd::AsyncFileDialog::new(),
            OfferedFiles::Images => {
                rfd::AsyncFileDialog::new().add_filter("Images", &image_file_extensions())
            }
        };
        let place_at = self.place_at;
        let handle = crate::file_picker::pick_paths(
            ctx.tasks,
            ctx.dialog_parent,
            dialog,
            |dialog| Box::pin(dialog.pick_files()),
            move |paths| {
                Box::new(super::Import {
                    paths,
                    large_files: None,
                    place_at,
                })
            },
            "files to import",
        )?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Importing files"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_window(ctx).and_then(|| match self.place_at {
            Some(place_at) => require_scene(ctx, place_at.scene),
            None => Availability::Available,
        })
    }

    fn display_name(&self) -> String {
        match self.offers {
            OfferedFiles::Any => "Import files...".to_owned(),
            OfferedFiles::Images => "Import image files...".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only opens the picker: the import is `project.import`'s.
impl StaticRisk for ImportDialog {
    const RISK: Risk = Risk::NonDestructive;
}
