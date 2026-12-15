//! The wires a bridge routes (`slots::Plug::Bridged`): the user's wire stays one wire, from its
//! source into its target, and the UiNodes placing its bridge's scenes are hidden, owned by the
//! wire ([`Owner::Wire`]). Compiling routes it through them ([`routed_through_bridges`]).

use super::{Owner, UiConnection, UiGraph, UiNodeIndex, interface_of};
use runtime::AuthoredId;
use scene_format::{SceneId, Scenes};
use slots::{ArchetypePart, Bridge, Interface, PlugEnd, PlugInto, SlotId, SlotPath};
use std::borrow::Cow;
use std::collections::BTreeMap;
use utils::{Result, ResultExt, internal_error};

/// A wire plugging through a bridge, by its target: the input `input` of the UiNode `node`.
#[derive(Clone, PartialEq, Debug)]
pub struct BridgedWire {
    pub node: AuthoredId,
    pub input: SlotId,
    pub bridge: Bridge,
}

/// The id of the UiNode placing `scene`, the `hop`-th scene of the bridge of the wire into the
/// input `input` of `node`: derived, so two peers placing it make one UiNode. A wire keeps it
/// whatever its source: it is keyed by its target, one wire per input.
pub fn bridge_step_id(node: AuthoredId, input: &SlotId, hop: u8, scene: SceneId) -> AuthoredId {
    node.derived(&format!("{input}/bridge {hop}/{scene}"))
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

/// `ui_graph` with each wire whose UiNodes its bridge places ([`Owner::Wire`]) routed through
/// them, in order: from its source into the first's input, from each one's output into the next's,
/// from the last's into its target, with the conversion chosen on it. `ui_graph` itself, borrowed,
/// when no wire has any.
pub(crate) fn routed_through_bridges<'a>(
    ui_graph: &'a UiGraph,
    scenes: &Scenes,
) -> Result<Cow<'a, UiGraph>> {
    let mut hops: BTreeMap<(AuthoredId, &SlotId), BTreeMap<u8, UiNodeIndex>> = BTreeMap::new();
    for (at, node) in ui_graph.nodes.iter().enumerate() {
        if let Some(Owner::Wire {
            node: to,
            input,
            hop,
        }) = &node.owner
        {
            let hops_of_wire = hops.entry((*to, input)).or_default();
            if hops_of_wire.insert(*hop, UiNodeIndex(at)).is_some() {
                return Err(internal_error!(
                    "two UiNodes are the scene {hop} of the bridge into '{input}' of {to}"
                ));
            }
        }
    }
    if hops.is_empty() {
        return Ok(Cow::Borrowed(ui_graph));
    }
    let mut routed = ui_graph.clone();
    let mut connections = Vec::with_capacity(routed.connections.len());
    for wire in std::mem::take(&mut routed.connections) {
        let target = (ui_graph.nodes.get(wire.to.0)).map(|node| (node.id, &wire.to_input.slot));
        let hops_of_wire = (wire.to_input.member.is_root())
            .then_some(target)
            .flatten()
            .and_then(|target| hops.get(&target));
        let Some(hops_of_wire) = hops_of_wire else {
            connections.push(wire);
            continue;
        };
        let (mut from_node, mut from_output) = (wire.from, wire.from_output.clone());
        for &step_node in hops_of_wire.values() {
            let node = &ui_graph.nodes[step_node.0];
            let interface = interface_of(&node.kind, scenes)?;
            let (input, output) = bridge_step_pins(&interface)
                .with_context(|| format!("routing a wire through '{}'", node.instance_label))?;
            connections.push(UiConnection {
                from: from_node,
                from_output,
                to: step_node,
                to_input: SlotPath::of_slot(input),
                conversion: None,
            });
            (from_node, from_output) = (step_node, SlotPath::of_slot(output));
        }
        connections.push(UiConnection {
            from: from_node,
            from_output,
            ..wire
        });
    }
    routed.connections = connections;
    Ok(Cow::Owned(routed))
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
                node: to.id,
                input: wire.to_input.slot.clone(),
                bridge,
            }),
            PlugInto::Allowed(_) | PlugInto::Refused { .. } => None,
        }
    };
    ui_graph.connections.iter().filter_map(bridged).collect()
}
