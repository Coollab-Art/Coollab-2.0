use crate::command::commands::graph::SetPinValue;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use slots::prelude::Value;
use std::time::Duration;
use utils::Result;

/// How long a controller rests before its next move starts another undo entry:
/// a MIDI control says nothing when it is let go.
const GESTURE_ENDS_AFTER: Duration = Duration::from_secs(1);

/// What a controller's move sends: `graph.set_pin_value` on a value a control
/// is mapped onto, its moves merged into one undo entry until it rests a
/// second.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DriveValue {
    pub node: NodeId,
    pub pin: SlotId,
    /// Of the type the pin shows.
    pub value: Value,
}

impl DriveValue {
    fn set_pin_value(&self) -> SetPinValue {
        SetPinValue {
            node: self.node,
            pin: self.pin.clone(),
            value: Some(self.value.clone()),
        }
    }
}

impl Command for DriveValue {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Box::new(self.set_pin_value()).execute(ctx)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        self.set_pin_value().availability(ctx)
    }

    fn display_name(&self) -> String {
        format!("Drive {}", self.pin)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::PinValue {
                node: self.node,
                pin: self.pin.clone(),
            },
            idle_timeout: Some(GESTURE_ENDS_AFTER),
        })
    }
}

impl StaticRisk for DriveValue {
    const RISK: Risk = Risk::Undoable;
}
