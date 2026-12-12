//! Which control of which device drives which value: the project's table of
//! controller mappings, many to many - a value driven by several controls, a
//! control driving several values. Saved, undone and synced with the rest of
//! the document. See `355-Controller Mappings.md`.

use super::{Document, NodeId, UiNode, input_id};
use crate::random::random_u64;
use control::{MappableKind, Mapping};
use serde::{Deserialize, Serialize};
use slots::{InputSlot, SlotId, ValueType};
use utils::{Result, ResultExt, user_error};

utils::hex_id!(
    /// Identifies a controller mapping, drawn at random when it is learned.
    MappingId,
    "controller mapping"
);

impl MappingId {
    pub fn new() -> Result<Self> {
        Ok(Self::from_raw(random_u64().context(
            "could not draw a random id for the controller mapping",
        )?))
    }
}

/// A control mapped onto the input `pin` of the UiNode `node`: the value it
/// takes while nothing is wired into it, which every placement of the
/// UiNode's scene shares. Lives as long as its UiNode
/// (`Edit::RemoveNode`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControllerMapping {
    pub node: NodeId,
    pub pin: SlotId,
    #[serde(flatten)]
    pub mapping: Mapping,
}

impl Document {
    pub fn controller_mappings(&self) -> impl Iterator<Item = (MappingId, &ControllerMapping)> {
        self.controller_mappings
            .iter()
            .map(|(id, mapping)| (*id, mapping))
    }

    pub fn controller_mapping(&self, id: MappingId) -> Option<&ControllerMapping> {
        self.controller_mappings.get(&id)
    }

    /// The mappings driving the input `pin` of the UiNode `node`.
    pub fn controller_mappings_of<'a>(
        &'a self,
        node: NodeId,
        pin: &'a SlotId,
    ) -> impl Iterator<Item = (MappingId, &'a ControllerMapping)> {
        (self.controller_mappings())
            .filter(move |(_, mapping)| mapping.node == node && mapping.pin == *pin)
    }

    /// The mappings whose UiNode `targets` accepts.
    pub(super) fn controller_mappings_targeting(
        &self,
        mut targets: impl FnMut(NodeId) -> bool,
    ) -> Vec<MappingId> {
        (self.controller_mappings())
            .filter(|(_, mapping)| targets(mapping.node))
            .map(|(id, _)| id)
            .collect()
    }

    /// The ValueType of the input `pin` of `node`, if a control can be mapped onto it: a single
    /// value a control can drive, nothing wired into it.
    pub fn verify_mappable(&self, node: NodeId, pin: &SlotId) -> Result<ValueType> {
        let ui_node = (self.node(node)).ok_or_else(|| user_error!("UiNode {node} is gone"))?;
        let input = input_id(pin.as_str());
        let slot = (ui_node.payload.scene_input(input))
            .ok_or_else(|| user_error!("its UiNode has no input '{pin}'"))?;
        if self.wired_inputs(node).contains(&input) {
            return Err(user_error!("a wire feeds input '{pin}'")
                .fix("remove the wire for a controller to drive the value"));
        }
        let shown = ui_node.payload.shown_type(slot);
        (shown.single_value_type().copied())
            .filter(|value_type| MappableKind::of(*value_type).is_some())
            .ok_or_else(|| {
                user_error!("input '{pin}' takes a {shown}, which no single control can drive")
                    .fix("map a number, an integer, a Bool, an Enum or an Event instead")
            })
    }

    /// Why `mapping` drives nothing, if it doesn't: its UiNode or its input gone
    /// (an ISF edited), a wire into its input, an input of a type it was not
    /// learned for, an action that suits it no longer (a project edited by
    /// hand). Kept, so editing back brings it back.
    pub fn verify_controller_mapping(&self, mapping: &ControllerMapping) -> Result<()> {
        let value_type = (self.verify_mappable(mapping.node, &mapping.pin))
            .map_err(|error| error.fix("remove the mapping"))?;
        mapping.mapping.verify_drives(value_type)?;
        mapping.mapping.verify_action(&mapping.mapping.action)
    }
}

/// Whether a control can be mapped onto the input `slot` of `node`: a single
/// value a control can drive.
pub fn is_mappable(node: &UiNode, slot: &InputSlot) -> bool {
    (node.shown_type(slot).single_value_type())
        .copied()
        .and_then(MappableKind::of)
        .is_some()
}
