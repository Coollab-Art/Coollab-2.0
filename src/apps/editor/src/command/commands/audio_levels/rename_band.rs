use super::{edit_bands, require_band, require_name};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use coollab_formats::BandId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Rename a band of an Audio Levels node: its output's label. Its wires and values stay: they name
/// it by its id, which is kept.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameBand {
    pub node: NodeId,
    pub band: BandId,
    pub name: String,
}

impl Command for RenameBand {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        edit_bands(ctx, self.node, "renaming a band", |bands| {
            bands.with_band_renamed(self.band, self.name.trim())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let available = require_band(ctx, self.node, self.band);
        if !matches!(available, Availability::Available) {
            return available;
        }
        require_name(&self.name)
    }

    fn display_name(&self) -> String {
        format!("Rename the band to {}", self.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RenameBand {
    const RISK: Risk = Risk::Undoable;
}
