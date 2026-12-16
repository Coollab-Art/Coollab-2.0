use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, HolderId, input_id};
use runtime::operations::prelude::DataType;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use slots::prelude::Value;
use utils::{OptionExt, Result, ResultExt};

/// Set the value of one of the value inputs nothing is wired into of a UiNode, a placement or a
/// Switcher's layer -
/// what a widget in the Inspector sends - a Value UiNode's value and an Input
/// UiNode's default among them (their input `own_value`), which recompiles
/// nothing, but on a rule's `drive_<role>` toggle, which does: turning one
/// on turns the other rules' toggles of that attribute off, and says so. A
/// value outside the input's domain is brought into it (clamped, or wrapped
/// round a cycle), and the answer says so. A value is of the type the input
/// shows - its UiNode's placement's: an input following the dimension, which
/// holds its value in 3D, keeps what a 2D value does not set (its z).
/// Consecutive values on the same input merge into one undo entry, which
/// `EndEntry` with the same key closes.
#[derive(Deserialize, JsonSchema)]
pub struct SetSlotValue {
    /// A UiNode's or a placement's id, `"1:2"`, or a layer's, `{"layer": "1:2"}`.
    #[serde(alias = "node")]
    pub holder: HolderId,
    /// The input's id, as its scene declares it: `own_value` for a Value
    /// UiNode's value or an Input UiNode's default.
    pub slot: SlotId,
    /// `{"Number": 0.5}`, `{"Integer": 2}`, `{"Vector2": [0.1, 0.2]}`..., of
    /// the type the input shows. `null` puts the input back to its default.
    pub value: Option<Value>,
}

impl Command for SetSlotValue {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let input = input_id(self.slot.as_str());
        let (values, slot) = (ctx.document.node_input(self.holder, &self.slot))
            .internal_context("setting an input availability found")?;
        let fitted = match &self.value {
            Some(value) => slot.fitted_if_outside(value, values.derived().dimension())?,
            None => None,
        };
        // Set in what the input holds: its 3D form for one following the dimension.
        let held = match fitted.clone().or_else(|| self.value.clone()) {
            Some(shown) => {
                let (held, _) = (values.slot_value_or_default(slot))
                    .internal_context("setting a value on an input only a wire feeds")?;
                Some(slot.contract.held_after_edit(&held, shown)?)
            }
            None => None,
        };
        let output = match &fitted {
            Some(fitted) => CommandOutput::Json(serde_json::json!({
                "asked": self.value,
                "set": fitted,
                "why": format!("input \"{}\" receives only the values of its domain", self.slot),
                "domain": slot.domain(values.derived().dimension()),
            })),
            None => CommandOutput::Nothing,
        };
        ctx.apply(Edit::SetSlotValue {
            id: self.holder,
            input,
            value: held,
        })?;
        Ok(output.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        slot_value_availability(ctx, self.holder, &self.slot, self.value.as_ref())
    }

    fn display_name(&self) -> String {
        format!("Set {}", self.slot)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::slot_value(self.holder, &self.slot),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetSlotValue {
    const RISK: Risk = Risk::Undoable;
}

/// Whether the input `slot` of `holder` can be set to `value`, or back to its default for `None`:
/// [`SetSlotValue`]'s availability, which a controller driving it shares.
pub(crate) fn slot_value_availability(
    ctx: &CommandContext,
    holder: HolderId,
    slot: &SlotId,
    value: Option<&Value>,
) -> Availability {
    let (values, declared) = match ctx.document.node_input(holder, slot) {
        Ok(found) => found,
        Err(error) => return Availability::from(&error),
    };
    if declared
        .fields(values.derived().dimension())
        .default
        .is_none()
    {
        return Availability::unavailable(format!(
            "input \"{slot}\" takes a {}, which only a wire can provide",
            declared.contract.slot_type()
        ));
    }
    let Some(value) = value else {
        return Availability::Available;
    };
    let shown = values.derived().shown_type(declared);
    if DataType::Slot(shown.clone()).holds(value) {
        Availability::Available
    } else {
        Availability::unavailable(format!(
            "input \"{slot}\" takes a {shown}, not a {}",
            DataType::of_value(value)
        ))
    }
}
