use super::available_band;
use crate::command::commands::graph::SetSlotValue;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::AuthoredId;
use coollab_formats::{AudioBand, BandId};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::prelude::{FrequencyValue, NumberValue, Value, band_center_and_width};
use utils::{OptionExt, Result, internal_error};

/// Set the lowest and the highest frequency a band of an Audio Levels node reads: its center and
/// its width at once, recompiling nothing - what dragging one of its edges does, the other staying
/// where it is. Consecutive spans of one band merge into one undo entry, which `EndEntry` with the
/// same key closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetBandSpan {
    pub node: AuthoredId,
    pub band: BandId,
    pub low_in_hertz: f64,
    pub high_in_hertz: f64,
}

impl SetBandSpan {
    /// The key of the undo entry the spans of `band` merge into.
    pub fn coalesce_key(node: AuthoredId, band: BandId) -> CoalesceKey {
        CoalesceKey::BandSpan { node, band }
    }

    /// The values it sets on `band`: its center and its width.
    fn slot_values(&self, band: &AudioBand) -> Result<[SetSlotValue; 2]> {
        let (center, width) = band_center_and_width(self.low_in_hertz, self.high_in_hertz);
        let set = |slot, value| SetSlotValue {
            node: self.node,
            slot,
            value: Some(value),
        };
        Ok([
            set(band.center_id()?, Value::Frequency(FrequencyValue(center))),
            set(band.width_id()?, Value::Number(NumberValue(width))),
        ])
    }
}

impl Command for SetBandSpan {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let band = (available_band(ctx, self.node, self.band).ok())
            .internal_context("the band whose span is set is gone, which availability checked")?;
        for set in self.slot_values(band)? {
            if let CommandCompletion::Unavailable { reason, .. } =
                ctx.execute_in_current_history_entry(Box::new(set))?
            {
                return Err(internal_error!(
                    "setting the span of a band, whose inputs availability found settable: {reason}"
                ));
            }
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if !(0.0 < self.low_in_hertz && self.low_in_hertz < self.high_in_hertz) {
            return Availability::unavailable(
                "a band's lowest frequency must be above 0 Hz and below its highest",
            );
        }
        let band = match available_band(ctx, self.node, self.band) {
            Ok(band) => band,
            Err(unavailable) => return unavailable,
        };
        match self.slot_values(band) {
            Ok(sets) => (sets.iter())
                .map(|set| set.availability(ctx))
                .find(|availability| *availability != Availability::Available)
                .unwrap_or(Availability::Available),
            Err(error) => Availability::from(&error),
        }
    }

    fn display_name(&self) -> String {
        format!(
            "Set a band from {:.0} Hz to {:.0} Hz",
            self.low_in_hertz, self.high_in_hertz
        )
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: Self::coalesce_key(self.node, self.band),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetBandSpan {
    const RISK: Risk = Risk::Undoable;
}
