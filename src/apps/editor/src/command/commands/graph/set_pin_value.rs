use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, NodeId, input_id, pin_takes};
use runtime::operations::prelude::DataType;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use slots::prelude::Value;
use utils::{OptionExt, Result};

/// Set the value of one of a UiNode's value inputs nothing is wired into -
/// what a widget in the Inspector sends - a Value UiNode's value and an Input
/// UiNode's default among them (their input `own_value`), which recompiles
/// nothing, but on a rule's `drive_<role>` toggle, which does: turning one
/// on turns the other rules' toggles of that attribute off, and says so. A
/// value outside the pin's domain is brought into it (clamped, or wrapped
/// round a cycle), and the answer says so. Consecutive values on the same
/// pin merge into one undo entry, which `EndEntry` with the same key closes.
#[derive(Deserialize, JsonSchema)]
pub struct SetPinValue {
    pub node: NodeId,
    /// The input's id, as its scene declares it: `own_value` for a Value
    /// UiNode's value or an Input UiNode's default.
    pub pin: SlotId,
    /// `{"Number": 0.5}`, `{"Integer": 2}`, `{"Vector2": [0.1, 0.2]}`... `null`
    /// puts the pin back to its default.
    pub value: Option<Value>,
}

impl SetPinValue {
    pub fn coalesce_key(&self) -> CoalesceKey {
        CoalesceKey::PinValue {
            node: self.node,
            pin: self.pin.clone(),
        }
    }
}

impl Command for SetPinValue {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let input = input_id(self.pin.as_str());
        let pin = (ctx.document.node(self.node))
            .and_then(|node| node.payload.scene_input(input))
            .with_internal_context(|| {
                format!(
                    "node {} has no pin \"{}\", which availability checked",
                    self.node, self.pin
                )
            })?;
        let fitted = match &self.value {
            Some(value) => pin.fitted_if_outside(value)?,
            None => None,
        };
        let output = match &fitted {
            Some(fitted) => CommandOutput::Json(serde_json::json!({
                "asked": self.value,
                "set": fitted,
                "why": format!("pin \"{}\" receives only the values of its domain", self.pin),
                "domain": pin.domain(),
            })),
            None => CommandOutput::Nothing,
        };
        ctx.apply(Edit::SetPinValue {
            id: self.node,
            input,
            value: fitted.or(self.value),
        })?;
        Ok(output.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(node) = ctx.document.node(self.node) else {
            return super::require_nodes(ctx, [&self.node]);
        };
        let Some(pin) = node.payload.scene_input(input_id(self.pin.as_str())) else {
            return Availability::Unavailable {
                reason: format!("node {} has no pin named \"{}\"", self.node, self.pin),
            };
        };
        if pin.default.is_none() {
            return Availability::Unavailable {
                reason: format!(
                    "pin \"{}\" takes a {}, which only a wire can provide",
                    self.pin,
                    pin.contract.slot_type()
                ),
            };
        }
        match &self.value {
            Some(value) if !pin_takes(pin, value) => Availability::Unavailable {
                reason: format!(
                    "pin \"{}\" takes a {}, not a {}",
                    self.pin,
                    pin.contract.slot_type(),
                    DataType::of_value(value)
                ),
            },
            _ => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        format!("Set {}", self.pin)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: self.coalesce_key(),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetPinValue {
    const RISK: Risk = Risk::Undoable;
}
