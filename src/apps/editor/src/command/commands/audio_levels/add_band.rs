use super::{edit_bands, require_audio_levels, require_name};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::AuthoredId;
use crate::random::random_u64;
use coollab_formats::{BandId, NewBand};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::{Result, ResultExt};

/// Add a band to an Audio Levels node, after its others: a Number output of its level, and inputs
/// of its center and its width, starting at `center_in_hertz` (1 kHz when left out), an octave
/// wide. Named `name`, or "Band <n>" after its place, a name none of its bands has.
/// Answers the id of the band, drawn at random, which the other `audio_levels` commands name it by.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddBand {
    pub node: AuthoredId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub center_in_hertz: Option<f64>,
    /// The new band's id, drawn ([`new_band_id`]) by a caller that goes on to name the band; a
    /// fresh one when left out.
    #[serde(skip)]
    pub band: Option<BandId>,
}

/// A fresh id for a band, drawn at random ([`BandId`]).
pub fn new_band_id() -> Result<BandId> {
    Ok(BandId::from_raw(
        random_u64().context("could not draw a random id for the band")?,
    ))
}

impl Command for AddBand {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let band = match self.band {
            Some(band) => band,
            None => new_band_id()?,
        };
        let mut new_band = NewBand {
            name: self.name.map(|name| name.trim().to_owned()),
            ..NewBand::default()
        };
        if let Some(center_in_hertz) = self.center_in_hertz {
            new_band.center_in_hertz = center_in_hertz;
        }
        edit_bands(ctx, self.node, "adding a band", |bands| {
            bands.with_band_added(band, new_band)
        })?;
        Ok(CommandOutput::Json(json!({ "band": band })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_audio_levels(ctx, self.node)
            .and_then(|| match &self.name {
                Some(name) => require_name(name),
                None => Availability::Available,
            })
            .and_then(|| match self.center_in_hertz {
                Some(center) if !(center.is_finite() && center > 0.0) => {
                    Availability::unavailable("a band's center is a frequency above 0 Hz")
                }
                Some(_) | None => Availability::Available,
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
