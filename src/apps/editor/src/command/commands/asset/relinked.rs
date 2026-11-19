use crate::command::commands::{project_folder, require_assets};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AssetFile, Edit};
use crate::project::FoundFile;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result, internal_error};

/// Point assets at the files `asset.relink` found for them, read off the UI
/// thread: a stored one is then copied in from there, a linked one reads it
/// where it is. One undo step.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Relinked {
    pub found: Vec<FoundFile>,
}

impl Command for Relinked {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        for found in self.found {
            let asset = ctx.document.asset(found.asset).with_internal_context(|| {
                format!("relinking asset {}, which is not there", found.asset)
            })?;
            let mut asset = asset.clone();
            match &asset.file {
                AssetFile::Stored { .. } => {
                    asset.copy_from = Some(found.path);
                    asset.content_hash = Some(found.content_hash);
                }
                AssetFile::Linked { .. } => {
                    let folder =
                        project_folder(ctx).internal_context("relinking with no project open")?;
                    asset.file = AssetFile::linked(&found.path, folder, &ctx.settings.machine_id)?;
                }
                AssetFile::Authored { .. } => {
                    return Err(internal_error!(
                        "relinking asset {}, which the document holds",
                        found.asset
                    ));
                }
            }
            asset.revision += 1;
            asset.refreshed_by = ctx.document.own_name();
            ctx.apply(Edit::UpdateAsset {
                id: found.asset,
                asset,
            })?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_assets(ctx, self.found.iter().map(|found| &found.asset))
    }

    fn display_name(&self) -> String {
        match self.found.len() {
            1 => "Relink a file".to_owned(),
            count => format!("Relink {count} files"),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Relinked {
    const RISK: Risk = Risk::Undoable;
}
