use super::require_mappable;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{ControllerMapping, Edit, MappingId, NodeId, input_id};
use control::{Control, Mapping, Reading};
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
    pub slot: SlotId,
    /// `{"device": "nanoKONTROL2", "channel": 0, "kind": {"ControlChange": 14}}`;
    /// the virtual controller is the device `Virtual controller`, its controls
    /// `{"Slider": 0}` to `{"Slider": 7}` and `{"Button": 0}` to `{"Button": 7}`.
    pub control: Control,
    /// How its control changes are read (`controllers.set_reading`); left out, read as
    /// positions until the control's messages show it is an endless encoder.
    #[serde(default)]
    pub reading: Option<Reading>,
}

impl Command for Map {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let node = &(ctx.document.node(self.node))
            .internal_context("mapping an input of a node availability found")?
            .payload;
        let input = (node.scene_input(input_id(self.slot.as_str())))
            .internal_context("mapping an input availability found")?;
        let (current, _) = (node.unwired_value(&SlotPath::of_slot(self.slot.clone())))
            .internal_context("mapping an input availability found a value on")?;
        let dimension = node.dimension();
        let reading = (self.reading).unwrap_or(Reading::unheard(self.control.kind));
        let mapping = Mapping::learned(
            self.control,
            reading,
            &current,
            &input.fields(dimension).editing_spec,
            input.display_range(dimension),
        )?;
        // Learned: what it waited for came.
        if ctx.controllers.is_learning(self.node, &self.slot) {
            ctx.controllers.learning = None;
        }
        let id = MappingId::new()?;
        ctx.apply(Edit::AddControllerMapping {
            id,
            mapping: ControllerMapping {
                node: self.node,
                slot: self.slot,
                mapping,
            },
        })?;
        Ok(CommandOutput::Json(json!({ "mapping": id })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_mappable(ctx, self.node, &self.slot).and_then(|| {
            if (ctx.document.controller_mappings_of(self.node, &self.slot))
                .any(|(_, mapping)| mapping.mapping.control == self.control)
            {
                return Availability::nothing_to_do(format!(
                    "{} already drives input \"{}\"",
                    self.control, self.slot
                ));
            }
            Availability::Available
        })
    }

    fn display_name(&self) -> String {
        format!("Map {} to {}", self.control, self.slot)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Map {
    const RISK: Risk = Risk::Undoable;
}
