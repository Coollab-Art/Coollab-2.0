use crate::command::commands::graph::{SetSlotValue, slot_value_availability};
use crate::command::commands::preview::{SetSpeed, speed_availability};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::{PreviewValue, ValueAddress};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::prelude::Value;
use std::time::Duration;
use utils::{OptionExt, Result, internal_error};

/// How long a controller rests before its next move starts another undo entry:
/// a MIDI control says nothing when it is let go.
const GESTURE_ENDS_AFTER: Duration = Duration::from_secs(1);

/// What a controller's move sends onto a value undo records: what sets the value at `target` as
/// its widget would, its moves merged into one undo entry until it rests a second.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DriveValue {
    /// `{"Input": {"holder": "1:2", "slot": "radius"}}` (a layer's holder `{"layer": "1:2"}`), or `{"Preview": "Speed"}`.
    pub target: ValueAddress,
    /// Of the type the target shows.
    pub value: Value,
}

impl Command for DriveValue {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let set: Box<dyn Command> = match self.target {
            ValueAddress::Input { holder, slot } => Box::new(SetSlotValue {
                holder,
                slot,
                value: Some(self.value),
            }),
            ValueAddress::Preview(PreviewValue::Speed) => Box::new(SetSpeed {
                speed: (self.value.scalar()).internal_context(
                    "driving the preview's speed to a value availability refuses",
                )?,
            }),
            target @ (ValueAddress::Preview(PreviewValue::Playing)
            | ValueAddress::PreviewEvent(_)) => {
                return Err(internal_error!(
                    "driving {target:?}, which availability refuses"
                ));
            }
        };
        set.execute(ctx)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match &self.target {
            ValueAddress::Input { holder, slot } => {
                slot_value_availability(ctx, *holder, slot, Some(&self.value))
            }
            ValueAddress::Preview(PreviewValue::Speed) => match self.value.scalar() {
                Some(speed) => speed_availability(ctx, speed),
                None => Availability::unavailable(format!(
                    "the preview's speed is a Number, not a {}",
                    self.value.value_type().label()
                )),
            },
            ValueAddress::Preview(PreviewValue::Playing) => Availability::unavailable(
                "whether the preview plays is no undoable value: send `preview.play` or `preview.pause`",
            ),
            ValueAddress::PreviewEvent(_) => Availability::unavailable(
                "an Event holds no value to drive: send `preview.reset_time`",
            ),
        }
    }

    fn display_name(&self) -> String {
        "Drive a value with a controller".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: self.target.coalesce_key()?,
            idle_timeout: Some(GESTURE_ENDS_AFTER),
        })
    }
}

impl StaticRisk for DriveValue {
    const RISK: Risk = Risk::Undoable;
}
