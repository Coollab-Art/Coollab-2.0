use super::switcher_of_layer;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::Edit;
use coollab_formats::LayerId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Rename a layer of a Switcher.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameLayer {
    pub layer: LayerId,
    pub name: String,
}

impl Command for RenameLayer {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        switcher_of_layer(ctx, self.layer)?;
        ctx.apply(Edit::RenameLayer {
            id: self.layer,
            name: self.name,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.name.trim().is_empty() {
            return Availability::unavailable("a layer needs a name");
        }
        Availability::from(&switcher_of_layer(ctx, self.layer))
    }

    fn display_name(&self) -> String {
        format!("Rename a layer to {}", self.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RenameLayer {
    const RISK: Risk = Risk::Undoable;
}
