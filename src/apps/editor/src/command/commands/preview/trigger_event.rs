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
/// node's value among them, for the preview's next step: a paused preview
/// fires it once it plays or its time is stepped. A moment, not a value:
/// nothing of the project changes, and there is nothing to undo.
#[derive(Clone, Hash, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TriggerEvent {
    pub node: NodeId,
    /// The input's id, as its scene declares it: `own_value` for a Value
    /// node's value or an Input node's default.
    pub slot: SlotId,
}

impl TriggerEvent {
    fn key(&self, document: &Document) -> Option<ValueKey> {
        document.unwired_input_key(self.node, &self.slot)
    }
}

impl Command for TriggerEvent {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let key = (self.key(ctx.document)).with_internal_context(|| {
            format!(
                "triggering \"{}\" of node {}, which availability refuses",
                self.slot, self.node
            )
        })?;
        ctx.events_to_trigger.push(key);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(node) = ctx.document.node(self.node) else {
            return require_nodes(ctx, [&self.node]);
        };
        let Some(slot) = node.payload.scene_input(input_id(self.slot.as_str())) else {
            return Availability::unavailable(format!(
                "node {} has no input named \"{}\"",
                self.node, self.slot
            ));
        };
        let slot_type = slot.contract.slot_type();
        if !slot_type.is_event() {
            return Availability::unavailable(format!(
                "input \"{}\" takes a {slot_type}, not an Event",
                self.slot
            ));
        }
        if !ctx.document.is_input_used(self.node, slot) {
            return Availability::unavailable(format!(
                "input \"{}\" of node {} is unused: what it changes is not driven. Turn on the toggle driving it to use it",
                self.slot, self.node
            ));
        }
        if !(self.key(ctx.document)).is_some_and(|key| ctx.preview.reads_value(&key)) {
            return Availability::unavailable(format!(
                "the preview does not read input \"{}\" of node {}: preview a scene running it, with nothing wired into the input",
                self.slot, self.node
            ));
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
