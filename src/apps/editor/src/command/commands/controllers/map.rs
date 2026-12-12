use super::require_mappable;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{ControllerMapping, Edit, MappingId, NodeId, input_id};
use control::{Control, Mapping};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use slots::{SlotId, SlotPath};
use utils::{OptionExt, Result};

/// Map a control onto a value input of a UiNode nothing is wired into: moving
/// the control then sets the value, as a slider drag does, for every placement
/// of the UiNode's scene. A continuous control spans the input's soft range and
/// picks its value up; a button triggers an Event, toggles a Bool, steps an
/// Enum and recalls the current value of anything else - each editable
/// afterwards (`controllers.set_range`, `set_takeover`, `set_action`). Answers
/// the mapping's id.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Map {
    pub node: NodeId,
    /// The input's id, as its scene declares it: `own_value` for a Value
    /// UiNode's value or an Input UiNode's default.
    pub pin: SlotId,
    /// `{"device": "nanoKONTROL2", "channel": 0, "kind": {"ControlChange": 14}}`;
    /// the virtual controller is the device `Virtual controller`, its controls
    /// `{"Slider": 0}` to `{"Slider": 7}` and `{"Button": 0}` to `{"Button": 7}`.
    pub control: Control,
}

impl Command for Map {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let node = &(ctx.document.node(self.node))
            .internal_context("mapping a pin of a node availability found")?
            .payload;
        let slot = (node.scene_input(input_id(self.pin.as_str())))
            .internal_context("mapping a pin availability found")?;
        let (current, _) = (node.unwired_value(&SlotPath::of_slot(self.pin.clone())))
            .internal_context("mapping a pin availability found a value on")?;
        let dimension = node.dimension();
        let mapping = Mapping::learned(
            self.control,
            &current,
            &slot.fields(dimension).editing_spec,
            slot.display_range(dimension),
        )?;
        // Learned: what it waited for came.
        if ctx.controllers.is_learning(self.node, &self.pin) {
            ctx.controllers.learning = None;
        }
        let id = MappingId::new()?;
        ctx.apply(Edit::AddControllerMapping {
            id,
            mapping: ControllerMapping {
                node: self.node,
                pin: self.pin,
                mapping,
            },
        })?;
        Ok(CommandOutput::Json(json!({ "mapping": id })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_mappable(ctx, self.node, &self.pin).and_then(|| {
            if (ctx.document.controller_mappings_of(self.node, &self.pin))
                .any(|(_, mapping)| mapping.mapping.control == self.control)
            {
                return Availability::nothing_to_do(format!(
                    "{} already drives pin \"{}\"",
                    self.control, self.pin
                ));
            }
            Availability::Available
        })
    }

    fn display_name(&self) -> String {
        format!("Map {} to {}", self.control, self.pin)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Map {
    const RISK: Risk = Risk::Undoable;
}
