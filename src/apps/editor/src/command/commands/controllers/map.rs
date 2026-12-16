use super::require_mappable;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{ControllerMapping, Edit, MappingId, ValueAddress};
use crate::mappable_value::ValueSources;
use control::{Action, Control, Mapping};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Map a control onto a value it can drive: an input of a UiNode nothing is wired into, for every
/// placement of the UiNode's scene, or the preview's speed, play state or time reset. Moving the
/// control then sets the value, as its widget does. A continuous control spans the value's soft
/// range on its scale and picks its value up; a button triggers an Event, toggles a Bool, steps an
/// Enum and recalls the current value of anything else - each editable afterwards
/// (`controllers.set_range`, `set_takeover`, `set_action`); how a control change is read is its
/// control's (`controllers.set_reading`). Answers the mapping's id.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Map {
    /// `{"Input": {"holder": "1:2", "slot": "radius"}}` (a layer's holder `{"layer": "1:2"}`) for an input of a UiNode (`own_value`
    /// for a Value UiNode's value or an Input UiNode's default), or
    /// `{"Preview": "Speed" | "Playing"}`, `{"PreviewEvent": "ResetTime"}`.
    pub target: ValueAddress,
    /// `{"device": "nanoKONTROL2", "channel": 0, "kind": {"ControlChange": 14}}`;
    /// the virtual controller is the device `Virtual controller`, its controls
    /// `{"Slider": 0}` to `{"Slider": 7}` and `{"Button": 0}` to `{"Button": 7}`.
    pub control: Control,
    /// What the control does, `{"Button": {"Set": ...}}`; learned from the value when none is
    /// given.
    #[serde(default)]
    pub action: Option<Action>,
}

impl Command for Map {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let value = self
            .target
            .resolve(ValueSources::of(ctx.document, ctx.preview.clock()))?;
        let mut mapping = Mapping::learned(self.control, &value)?;
        if let Some(action) = self.action {
            mapping.verify_action(&action)?;
            mapping.action = action;
        }
        // Learned: what it waited for came.
        if ctx.controllers.is_learning(&self.target) {
            ctx.controllers.learning = None;
        }
        let id = MappingId::new()?;
        ctx.apply(Edit::AddControllerMapping {
            id,
            mapping: ControllerMapping {
                target: self.target,
                mapping,
            },
        })?;
        Ok(CommandOutput::Json(json!({ "mapping": id })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_mappable(ctx, &self.target).and_then(|| {
            if (ctx.document.controller_mappings_of(&self.target))
                .any(|(_, mapping)| mapping.mapping.control == self.control)
            {
                return Availability::nothing_to_do(format!(
                    "{} already drives {}",
                    self.control,
                    self.target.label(ctx.document)
                ));
            }
            Availability::Available
        })
    }

    fn display_name(&self) -> String {
        format!("Map {} to a value", self.control)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Map {
    const RISK: Risk = Risk::Undoable;
}
