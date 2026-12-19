use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, HolderId};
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
    /// A UiNode's or a placement's id, `"1:2"`, or a layer's, `{"layer": "1:2"}`.
    #[serde(alias = "node")]
    pub holder: HolderId,
    /// The input's id, as its scene declares it: `own_value` for a Value
    /// node's value or an Input node's default.
    pub slot: SlotId,
}

impl TriggerEvent {
    fn key(&self, document: &Document) -> Option<ValueKey> {
        document.unwired_input_key(self.holder, &self.slot)
    }
}

impl Command for TriggerEvent {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let key = (self.key(ctx.document)).with_internal_context(|| {
            format!(
                "triggering \"{}\" of {}, which availability refuses",
                self.slot, self.holder
            )
        })?;
        ctx.events_to_trigger.push(key);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let declared = match ctx.document.node_input(self.holder, &self.slot) {
            Ok((_, declared)) => declared,
            Err(error) => return Availability::from(&error),
        };
        let slot_type = declared.contract.slot_type();
        if !slot_type.is_event() {
            return Availability::unavailable(format!(
                "input \"{}\" takes a {slot_type}, not an Event",
                self.slot
            ));
        }
        if !ctx.document.is_input_used(self.holder, declared) {
            return Availability::unavailable(format!(
                "input \"{}\" of {} is unused: what it changes is not driven. Turn on the toggle driving it to use it",
                self.slot, self.holder
            ));
        }
        let is_read = (self.key(ctx.document)).is_some_and(|key| ctx.preview.reads_value(&key));
        if !is_read && ctx.document.is_input_default(self.holder, &self.slot) {
            return Availability::unavailable(format!(
                "{} is an input of its scene, whose default is read only while the scene is shown on its own: trigger the input of the node or the clip placing the scene",
                self.holder
            ));
        }
        if !is_read {
            return Availability::unavailable(format!(
                "the preview does not read input \"{}\" of {}: preview a scene running it, with nothing wired into the input",
                self.slot, self.holder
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
