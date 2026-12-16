//! The wires a bridge routes (`slots::Plug::Bridged`): the user's wire stays one wire, from its
//! source into its target, and the placements of its bridge's scenes are nested in it
//! ([`super::UiConnection::bridge`]). Compiling routes it through them, in order
//! (`SceneLowering::canvas_feeds_into`).

use super::{UiConnection, UiGraph, interface_of};
use crate::ui_graph::NodeId;
use scene_format::{SceneId, ScenePlacementId, Scenes};
use slots::{ArchetypePart, Bridge, Interface, PlugEnd, PlugInto, SlotId};
use utils::{Result, internal_error};

/// A wire plugging through a bridge, by its target: the input `input` of the UiNode `node`.
#[derive(Clone, PartialEq, Debug)]
pub struct BridgedWire {
    pub node: NodeId,
    pub input: SlotId,
    pub bridge: Bridge,
}

/// The id of the placement of `scene`, the `hop`-th scene of the bridge of the wire into the
/// input `input` of `node`: derived, so two peers placing it make one. A wire keeps it whatever
/// its source: it is keyed by its target, one wire per input.
pub fn bridge_step_id(node: NodeId, input: &SlotId, hop: u8, scene: SceneId) -> ScenePlacementId {
    (node.derived(&format!("{input}/bridge {hop}/{scene}"))).of_its_placement()
}

/// The input and the output of a scene a bridge routes a wire through: those playing
/// `modifier.input` and `modifier.output`. Only shipped entries are bridges' scenes, so one
/// playing neither is our bug.
pub fn bridge_step_pins(interface: &Interface) -> Result<(SlotId, SlotId)> {
    let input = interface.input_playing(ArchetypePart::ModifierInput);
    let output = interface.output_playing(ArchetypePart::ModifierOutput);
    match (input, output) {
        (Some(input), Some(output)) => Ok((input.contract.id.clone(), output.contract.id.clone())),
        _ => Err(internal_error!(
            "a scene a wire is routed through plays no modifier.input or no modifier.output"
        )),
    }
}

/// The wires of `ui_graph` plugging through a bridge, its target's placement bound with the wire,
/// at its source's declared type.
// TODO(Slots) at the type its source's placement binds, as the editor's projection does, for a
// wire out of a generic slot.
pub(super) fn declared_bridged_wires(ui_graph: &UiGraph, scenes: &Scenes) -> Vec<BridgedWire> {
    let bridged = |wire: &UiConnection| {
        if !wire.from_output.member.is_root() || !wire.to_input.member.is_root() {
            return None;
        }
        let (from, to) = (
            ui_graph.nodes.get(wire.from.0)?,
            ui_graph.nodes.get(wire.to.0)?,
        );
        let from_interface = interface_of(&from.kind, scenes).ok()?;
        let output = from_interface.output_contract_at(&wire.from_output)?;
        let from_type = output.slot_type();
        let to_interface = interface_of(&to.kind, scenes).ok()?;
        let plugged = to_interface.plug_into(
            &wire.to_input,
            wire.to_input.slot.as_str(),
            PlugEnd::of_output(&from_type, Some(output)),
            None,
            |_| None,
        );
        match plugged {
            PlugInto::Bridged { bridge, .. } => Some(BridgedWire {
                node: to.id(),
                input: wire.to_input.slot.clone(),
                bridge,
            }),
            PlugInto::Allowed(_) | PlugInto::Refused { .. } => None,
        }
    };
    ui_graph.connections.iter().filter_map(bridged).collect()
}
