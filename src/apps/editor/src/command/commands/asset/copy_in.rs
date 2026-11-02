use crate::command::commands::{project_folder, require_assets};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AssetFile, AssetId};
use crate::project::copy_in;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Copy a linked file into the project, for the teammates who miss it: the
/// asset is stored from then on, and their sync brings it. What the machine
/// that linked it does by itself; this is for anyone else who has it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopyIn {
    pub asset: AssetId,
}

impl Command for CopyIn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let folder = project_folder(ctx).internal_context("copying in with no project open")?;
        let copy = copy_in(ctx.document, folder, self.asset).with_internal_context(|| {
            format!("copying in asset {}, which is not linked", self.asset)
        })?;
        ctx.tasks.spawn(copy)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let is_linked = ctx
            .document
            .asset(self.asset)
            .is_some_and(|asset| matches!(asset.file, AssetFile::Linked { .. }));
        if !is_linked {
            return Availability::Unavailable {
                reason: format!("asset {} is not a linked file", self.asset),
            };
        }
        if ctx.origins.missing.contains(&self.asset) {
            return Availability::Unavailable {
                reason: "the file is missing on this computer too".to_owned(),
            };
        }
        require_assets(ctx, [&self.asset])
    }

    fn display_name(&self) -> String {
        "Copy the file into the project for the others".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Changes no file of the user's: it copies one, and stores the asset.
impl StaticRisk for CopyIn {
    const RISK: Risk = Risk::NonDestructive;
}
