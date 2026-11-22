use crate::command::commands::require_nodes;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, NodeId, input_id};
use runtime::ValueKey;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::{OptionExt, Result};

/// Trigger an Event input of a node nothing is wired into, an Event Value
/// node's value among them, for the preview's next frame (its first step).
/// A moment, not a value: nothing of the project changes, and there is
/// nothing to undo.
#[derive(Clone, Hash, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TriggerEvent {
    pub node: NodeId,
    /// The input's id, as its scene declares it: `own_value` for a Value
    /// node's value or an Input node's default.
    pub pin: SlotId,
}

impl TriggerEvent {
    fn key(&self, document: &Document) -> Option<ValueKey> {
        document.unwired_input_key(self.node, &self.pin)
    }
}

impl Command for TriggerEvent {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let key = (self.key(ctx.document)).with_internal_context(|| {
            format!(
                "triggering \"{}\" of node {}, which availability refuses",
                self.pin, self.node
            )
        })?;
        ctx.events_to_trigger.push(key);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(node) = ctx.document.node(self.node) else {
            return require_nodes(ctx, [&self.node]);
        };
        let Some(pin) = node.payload.scene_input(input_id(self.pin.as_str())) else {
            return Availability::Unavailable {
                reason: format!("node {} has no pin named \"{}\"", self.node, self.pin),
            };
        };
        let slot_type = pin.contract.slot_type();
        if !slot_type.is_event() {
            return Availability::Unavailable {
                reason: format!("pin \"{}\" takes a {slot_type}, not an Event", self.pin),
            };
        }
        if !ctx.document.is_input_used(self.node, pin) {
            return Availability::Unavailable {
                reason: format!(
                    "pin \"{}\" of node {} is unused: what it changes is not driven. Turn on the toggle driving it to use it",
                    self.pin, self.node
                ),
            };
        }
        if !(self.key(ctx.document)).is_some_and(|key| ctx.preview.reads_value(&key)) {
            return Availability::Unavailable {
                reason: format!(
                    "the preview does not read pin \"{}\" of node {}: preview a scene running it, with nothing wired into the pin",
                    self.pin, self.node
                ),
            };
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Trigger the event".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It changes the preview for a frame, nothing of the project.
impl StaticRisk for TriggerEvent {
    const RISK: Risk = Risk::NonDestructive;
}
