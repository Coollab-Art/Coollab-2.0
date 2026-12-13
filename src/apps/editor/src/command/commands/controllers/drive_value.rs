use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::ValueAddress;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::prelude::Value;
use std::time::Duration;
use utils::Result;

/// How long a controller rests before its next move starts another undo entry:
/// a MIDI control says nothing when it is let go.
const GESTURE_ENDS_AFTER: Duration = Duration::from_secs(1);

/// What a controller's move sends: what sets the value at `target` as its widget would -
/// `graph.set_slot_value` on a UiNode's input, `preview.set_speed`, `preview.play` or
/// `preview.pause` - its moves merged into one undo entry until it rests a second.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DriveValue {
    /// `{"NodeInput": {"node": "1:2", "slot": "radius"}}`, or `{"Preview": "Speed"}`,
    /// `{"Preview": "Playing"}`.
    pub target: ValueAddress,
    /// Of the type the target shows.
    pub value: Value,
}

impl Command for DriveValue {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        self.target.setter(self.value)?.execute(ctx)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match self.target.setter(self.value.clone()) {
            Ok(setter) => setter.availability(ctx),
            Err(error) => Availability::from(&error),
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
