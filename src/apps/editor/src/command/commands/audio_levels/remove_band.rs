use super::{available_bands, edit_bands};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use coollab_formats::BandId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Remove a band from an Audio Levels node, and with it its output and its inputs. Its last band
/// stays: delete the node instead.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveBand {
    pub node: NodeId,
    pub band: BandId,
}

impl Command for RemoveBand {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        edit_bands(ctx, self.node, "removing a band", |bands| {
            bands.with_band_removed(self.band)
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match available_bands(ctx, self.node) {
            Ok(bands) => Availability::from(&bands.with_band_removed(self.band)),
            Err(unavailable) => unavailable,
        }
    }

    fn display_name(&self) -> String {
        format!("Remove the band {}", self.band)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RemoveBand {
    const RISK: Risk = Risk::Undoable;
}
