use crate::command::commands::require_nodes;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{ControllerMapping, Edit, MappingId, NodeId, input_id, is_mappable};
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
            slot.domain(dimension).as_ref(),
        )?;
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
        let Some(node) = ctx.document.node(self.node) else {
            return require_nodes(ctx, [&self.node]);
        };
        let input = input_id(self.pin.as_str());
        let Some(slot) = node.payload.scene_input(input) else {
            return Availability::unavailable(format!(
                "node {} has no pin named \"{}\"",
                self.node, self.pin
            ));
        };
        if !is_mappable(&node.payload, slot) {
            return Availability::unavailable(format!(
                "pin \"{}\" takes a {}, which no single control can drive: map a number, an integer, a Bool, an Enum or an Event",
                self.pin,
                node.payload.shown_type(slot)
            ));
        }
        if ctx.document.wired_inputs(self.node).contains(&input) {
            return Availability::unavailable(format!(
                "a wire feeds pin \"{}\": a controller drives only a value nothing is wired into",
                self.pin
            ));
        }
        if (ctx.document.controller_mappings_of(self.node, &self.pin))
            .any(|(_, mapping)| mapping.mapping.control == self.control)
        {
            return Availability::nothing_to_do(format!(
                "{} already drives pin \"{}\"",
                self.control, self.pin
            ));
        }
        Availability::Available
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
