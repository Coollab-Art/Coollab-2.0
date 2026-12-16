//! Which control of which device drives which value: the project's table of
//! controller mappings, many to many - a value driven by several controls, a
//! control driving several values. Saved, undone and synced with the rest of
//! the document. See `355-Controller Mappings.md`.

use super::{Derived, Document, HolderId};
use crate::random::random_u64;
use control::{ControlChangeId, MappableKind, Mapping, Reading};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use slots::{InputSlot, SlotId, ValueType};
use std::collections::BTreeSet;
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

/// The name of a value the user sees and a control can drive, as a mapping stores it: one variant
/// per family of values, so a saved project names each in a vocabulary that stays stable. What it
/// resolves to, and the commands driving it, are `mappable_value.rs`'s.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum ValueAddress {
    /// The value the input `slot` of `holder` takes while nothing is wired into it: a UiNode's,
    /// which every placement of its scene shares - `own_value` for a Value UiNode's value or an
    /// Input UiNode's default -, a placement's, or a Switcher layer's.
    #[serde(alias = "NodeInput")]
    Input {
        #[serde(alias = "node")]
        holder: HolderId,
        slot: SlotId,
    },
    /// A value of the preview's playback.
    Preview(PreviewValue),
    /// An Event of the preview's playback.
    PreviewEvent(PreviewEvent),
}

/// What of the preview's playback a control can set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum PreviewValue {
    /// How fast it plays: the project's, undoable.
    Speed,
    /// Whether it plays: this user's, never undone.
    Playing,
}

/// What of the preview's playback a control can trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum PreviewEvent {
    /// Starts it over at time 0.
    ResetTime,
}

/// A control mapped onto the value at `target`. One onto an input lives as long as what holds it
/// (`Edit::RemoveNode`, `Edit::RemoveLayer`); one onto the preview is never broken by an edit of
/// the graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControllerMapping {
    pub target: ValueAddress,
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

    /// How `control`'s messages are read, shared by every mapping of it: as none were heard yet
    /// until it was heard or picked.
    pub fn control_reading(&self, control: &ControlChangeId) -> Reading {
        (self.control_readings.get(control).copied()).unwrap_or_else(Reading::unheard)
    }

    /// The mappings driving the value at `target`.
    pub fn controller_mappings_of<'a>(
        &'a self,
        target: &ValueAddress,
    ) -> impl Iterator<Item = (MappingId, &'a ControllerMapping)> {
        (self.controller_mappings()).filter(move |(_, mapping)| mapping.target == *target)
    }

    /// The mappings onto an input of what `targets` accepts.
    pub(super) fn controller_mappings_targeting(
        &self,
        mut targets: impl FnMut(HolderId) -> bool,
    ) -> Vec<MappingId> {
        (self.controller_mappings())
            .filter(|(_, mapping)| match &mapping.target {
                ValueAddress::Input { holder, .. } => targets(*holder),
                ValueAddress::Preview(_) | ValueAddress::PreviewEvent(_) => false,
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// Removes the mappings onto an input of one of `holders`: what goes with them.
    pub(super) fn remove_mappings_onto(&self, holders: &BTreeSet<HolderId>) -> Result<()> {
        for mapping in self.controller_mappings_targeting(|holder| holders.contains(&holder)) {
            super::store::remove_controller_mapping(&self.loro, mapping)?;
        }
        Ok(())
    }
}

/// Whether a control could be mapped onto the input `slot` of `node`, were nothing wired into
/// it: a single value a control can drive.
pub fn is_mappable(node: &Derived, slot: &InputSlot) -> bool {
    mappable_value_type(node, slot).is_ok()
}

/// The ValueType a control mapped onto the input `slot` of `node` drives, if one can: a single
/// value of a type a control can drive.
pub(crate) fn mappable_value_type(node: &Derived, slot: &InputSlot) -> Result<ValueType> {
    let shown = node.shown_type(slot);
    (shown.single_value_type().copied())
        .filter(|value_type| MappableKind::of(*value_type).is_some())
        .ok_or_else(|| {
            user_error!(
                "input '{}' takes a {shown}, which no single control can drive",
                slot.contract.id
            )
            .fix("map a number, an integer, a Bool, an Enum or an Event instead")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::NodeId;
    use coollab_formats::LayerId;

    fn address(holder: impl Into<HolderId>) -> ValueAddress {
        ValueAddress::Input {
            holder: holder.into(),
            slot: SlotId::new("radius").unwrap(),
        }
    }

    /// A mapping saved before layers held values, as `NodeInput { node }`, still names its UiNode.
    #[test]
    fn an_address_of_an_older_build_reads() {
        let older = serde_json::json!({"NodeInput": {"node": NodeId::new(1, 2), "slot": "radius"}});
        let read: ValueAddress = serde_json::from_value(older).unwrap();
        assert_eq!(read, address(NodeId::new(1, 2)));
    }

    /// A UiNode's holder and a layer's, of the same numbers, read back as what they were.
    #[test]
    fn a_holder_reads_back_as_its_kind() {
        for written in [address(NodeId::new(1, 2)), address(LayerId::new(1, 2))] {
            let json = serde_json::to_value(&written).unwrap();
            assert_eq!(
                serde_json::from_value::<ValueAddress>(json).unwrap(),
                written
            );
        }
    }
}
