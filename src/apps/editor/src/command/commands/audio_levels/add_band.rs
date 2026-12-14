use super::{edit_bands, require_audio_levels, require_name};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Add a band to an Audio Levels node, after its others: a Number output of its level, and inputs
/// of its center and its width, starting at 1 kHz, an octave wide. Named `name`, or "Band <n>"
/// after its place, a name none of its bands has.
/// Answers the id of the band, which the other `audio_levels` commands name it by.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddBand {
    pub node: NodeId,
    #[serde(default)]
    pub name: Option<String>,
}

impl Command for AddBand {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let mut added = None;
        edit_bands(ctx, self.node, "adding a band", |bands| {
            let (bands, id) = bands.with_band_added(self.name.as_deref().map(str::trim));
            added = Some(id);
            Ok(bands)
        })?;
        Ok(CommandOutput::Json(json!({ "band": added })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_audio_levels(ctx, self.node).and_then(|| match &self.name {
            Some(name) => require_name(name),
            None => Availability::Available,
        })
    }

    fn display_name(&self) -> String {
        match &self.name {
            Some(name) => format!("Add the band {name}"),
            None => "Add a band".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddBand {
    const RISK: Risk = Risk::Undoable;
}
