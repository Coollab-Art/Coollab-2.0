use super::{available_when, switcher_of_layer};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::Edit;
use coollab_formats::LayerId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Remove a layer of a Switcher, with its clips, its transition and its blend, and the controller
/// mappings onto them.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveLayer {
    pub layer: LayerId,
}

impl Command for RemoveLayer {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        switcher_of_layer(ctx, self.layer)?;
        ctx.apply(Edit::RemoveLayer(self.layer))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(switcher_of_layer(ctx, self.layer).map(|_| ()))
    }

    fn display_name(&self) -> String {
        "Remove a layer".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RemoveLayer {
    const RISK: Risk = Risk::Undoable;
}
