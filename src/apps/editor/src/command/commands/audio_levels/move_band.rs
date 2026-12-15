use super::{edit_bands, require_band};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::AuthoredId;
use coollab_formats::BandId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Move a band of an Audio Levels node to `index` among its bands (from 0; past the last, last):
/// its output and its inputs move with it, its wires and values staying on it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveBand {
    pub node: AuthoredId,
    pub band: BandId,
    pub index: usize,
}

impl Command for MoveBand {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        edit_bands(ctx, self.node, "moving a band", |bands| {
            bands.with_band_moved(self.band, self.index)
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_band(ctx, self.node, self.band)
    }

    fn display_name(&self) -> String {
        format!("Move a band to position {}", self.index + 1)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for MoveBand {
    const RISK: Risk = Risk::Undoable;
}
