use super::{available_bands, require_band};
use crate::command::commands::graph::SetSlotValue;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::NodeId;
use coollab_formats::BandId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::prelude::{FrequencyValue, NumberValue, Value};
use utils::{OptionExt, Result, user_error};

/// Set the lowest and the highest frequency a band of an Audio Levels node reads: its center and
/// its width at once, recompiling nothing - what dragging one of its edges does, the other staying
/// where it is. Consecutive spans of one band merge into one undo entry, which `EndEntry` with the
/// same key closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetBandSpan {
    pub node: NodeId,
    pub band: BandId,
    pub low_in_hertz: f64,
    pub high_in_hertz: f64,
}

impl SetBandSpan {
    /// The key of the undo entry the spans of `band` merge into.
    pub fn coalesce_key(node: NodeId, band: BandId) -> CoalesceKey {
        CoalesceKey::BandSpan { node, band }
    }
}

impl Command for SetBandSpan {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let band = (available_bands(ctx, self.node).ok())
            .and_then(|bands| bands.band(self.band))
            .internal_context("setting the span of a band availability found")?;
        let (center_slot, width_slot) = (band.center_id()?, band.width_id()?);
        let center = (self.low_in_hertz * self.high_in_hertz).sqrt();
        let width = (self.high_in_hertz / self.low_in_hertz).log2();
        let values = [
            (center_slot, Value::Frequency(FrequencyValue(center))),
            (width_slot, Value::Number(NumberValue(width))),
        ];
        for (slot, value) in values {
            let set = SetSlotValue {
                node: self.node,
                slot,
                value: Some(value),
            };
            if let CommandCompletion::Unavailable { reason, .. } =
                ctx.execute_in_current_history_entry(Box::new(set))?
            {
                return Err(user_error!("could not set the span of a band: {reason}"));
            }
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_band(ctx, self.node, self.band).and_then(|| {
            if 0.0 < self.low_in_hertz && self.low_in_hertz < self.high_in_hertz {
                Availability::Available
            } else {
                Availability::unavailable(
                    "a band's lowest frequency must be above 0 Hz and below its highest",
                )
            }
        })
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
