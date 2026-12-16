pub(in crate::command) mod add_node;
pub(in crate::command) mod collapse_into_input;
pub(in crate::command) mod connect;
pub(in crate::command) mod connect_to_output;
pub(in crate::command) mod convert_to_input;
pub(in crate::command) mod convert_to_local_value;
pub(in crate::command) mod copy;
pub(in crate::command) mod cut;
pub(in crate::command) mod delete;
pub(in crate::command) mod duplicate;
pub(in crate::command) mod expand_bridge;
pub(in crate::command) mod expand_into_node;
pub(in crate::command) mod halve_resolution_scale;
pub(in crate::command) mod move_node_into_wire;
pub(in crate::command) mod move_nodes;
pub(in crate::command) mod move_nodes_by;
pub(in crate::command) mod paste;
pub(in crate::command) mod pick_implementation;
pub(in crate::command) mod pick_scene;
pub(in crate::command) mod portable_nodes;
pub(in crate::command) mod recompose_pin;
pub(in crate::command) mod reset_wire_conversion;
pub(in crate::command) mod set_bake;
pub(in crate::command) mod set_editing_spec;
pub(in crate::command) mod set_enabled;
pub(in crate::command) mod set_expression;
pub(in crate::command) mod set_filter;
pub(in crate::command) mod set_label;
pub(in crate::command) mod set_placed_as;
pub(in crate::command) mod set_resolution_scale;
pub(in crate::command) mod set_slot_value;
pub(in crate::command) mod set_wire_conversion;
pub(in crate::command) mod split_pin;
pub(in crate::command) mod update_all_nodes;
pub(in crate::command) mod update_only_node;

pub use add_node::AddNode;
pub use collapse_into_input::CollapseIntoInput;
pub use connect::Connect;
pub use connect_to_output::ConnectToOutput;
pub use convert_to_input::ConvertToInput;
pub use convert_to_local_value::ConvertToLocalValue;
pub use copy::Copy;
pub use cut::Cut;
pub use delete::Delete;
pub use duplicate::Duplicate;
pub use expand_bridge::ExpandBridge;
pub use expand_into_node::ExpandIntoNode;
pub use halve_resolution_scale::HalveResolutionScale;
pub use move_node_into_wire::MoveNodeIntoWire;
pub use move_nodes::MoveNodes;
pub use move_nodes_by::MoveNodesBy;
pub use paste::Paste;
pub use pick_implementation::PickImplementation;
pub use pick_scene::PickScene;
pub use portable_nodes::PortableNodes;
pub use recompose_pin::RecomposePin;
pub use reset_wire_conversion::ResetWireConversion;
pub use set_bake::SetBake;
pub use set_editing_spec::SetEditingSpec;
pub use set_enabled::SetEnabled;
pub use set_expression::SetExpression;
pub use set_filter::SetFilter;
pub use set_label::SetLabel;
pub use set_placed_as::{SetPlacedAs, placed_as_label};
pub use set_resolution_scale::SetResolutionScale;
pub use set_slot_value::SetSlotValue;
pub(crate) use set_slot_value::slot_value_availability;
pub use set_wire_conversion::SetWireConversion;
pub use split_pin::SplitPin;
pub use update_all_nodes::UpdateAllNodes;
pub use update_only_node::UpdateOnlyNode;

pub(in crate::command) use add_node::add_node;

use super::{require_canvas_nodes, require_graph_scene, require_nodes};
use crate::command::{Availability, CommandContext};
use crate::document::{Document, Edit, NodeId, SceneId, UiNodeKind};
use crate::placeable::PlaceAt;
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use slots::EditingSpec;
use slots::{Side, SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use utils::OptionExt;

/// What `place_at` names, when there is one, is still there: its scene, or
/// its wire.
pub(in crate::command) fn require_place_at(
    ctx: &CommandContext,
    place_at: Option<PlaceAt>,
) -> Availability {
    match place_at {
        None => Availability::Available,
        Some(PlaceAt::Free { scene, .. }) => require_graph_scene(ctx, scene),
        Some(PlaceAt::CompletingWire { dangling, .. }) => {
            require_nodes(ctx, [dangling.node()].iter())
        }
        Some(PlaceAt::IntoWire { wire, .. }) => require_wire(ctx, wire),
    }
}

/// The edits that put `wire` in place, storing on it what connecting it stores
/// (`Document::conversion_on_plugging`). Every input holds one wire, so an input already wired is
/// rewired in place - that is the command's job, not the graph's (`egui-noodle` allows several)
/// nor `AddWire`'s (which refuses) - and the conversion chosen for its old source goes. Empty
/// when the wire is already there.
fn connect_edits(document: &Document, wire: Wire<NodeId>) -> Vec<Edit> {
    if document.shows_wire(wire) {
        return Vec::new();
    }
    let conversion = document.conversion_on_plugging(wire);
    // A function nested in the input goes, as a wire there would: the user's wire feeds it now.
    if let Some(nested) = document.nested_into(wire.to) {
        return vec![Edit::RemoveNode(nested), Edit::AddWire { wire, conversion }];
    }
    // A wire the graph hides counts too: the document holds it. A missing UiNode is reported by
    // `AddWire`.
    if !document.holds_wire_into(wire.to) {
        return vec![Edit::AddWire { wire, conversion }];
    }
    let mut edits = vec![Edit::Rewire(wire)];
    if document.wire_conversion(wire.to) != conversion.as_ref() {
        edits.push(Edit::SetWireConversion {
            to: wire.to,
            conversion,
        });
    }
    edits
}

/// `wire`, or else the one wire selected, alone: what a command acting on a
/// wire acts on when it is not named.
fn wire_or_selected(ctx: &CommandContext, wire: Option<Wire<NodeId>>) -> Option<Wire<NodeId>> {
    wire.or_else(|| {
        let selection = ctx.node_graph.canvas_selection(ctx.document)?;
        match (selection.nodes.is_empty(), selection.wires.len()) {
            (true, 1) => selection.wires.first().copied(),
            _ => None,
        }
    })
}

/// The wire a command acting on `wire`, or else the one selected, acts on;
/// why it cannot run when there is none or it is gone.
fn available_wire(
    ctx: &CommandContext,
    wire: Option<Wire<NodeId>>,
) -> Result<Wire<NodeId>, Availability> {
    let Some(wire) = wire_or_selected(ctx, wire) else {
        return Err(Availability::unavailable(
            "no wire is selected - click a wire, or pass `wire`",
        ));
    };
    match require_wire(ctx, wire) {
        Availability::Available => Ok(wire),
        unavailable @ Availability::Unavailable { .. } => Err(unavailable),
    }
}

/// The edits that remove the UiNodes `nodes` - each with every wire touching
/// it - plus `wires`, then close the chains they sat in with `reconnections`. A
/// UiNode playing its scene's part stays, with the wires touching it unless
/// `wires` lists them; `reconnections` must not pass over it, as the canvas's
/// don't (`NodeContent::may_be_removed`).
fn delete_edits(
    document: &Document,
    nodes: &[NodeId],
    wires: &[Wire<NodeId>],
    reconnections: &[Wire<NodeId>],
) -> Vec<Edit> {
    let removed: Vec<NodeId> = (nodes.iter().copied())
        .filter(|node| is_removable(document, *node))
        .collect();
    let mut edits: Vec<Edit> = wires
        .iter()
        .filter(|wire| {
            !removed.contains(&wire.from.node)
                && !removed.contains(&wire.to.node)
                && document.shows_wire(**wire)
        })
        .map(|wire| Edit::RemoveWire(*wire))
        .collect();
    edits.extend(filters_naming_none_of(document, &removed));
    edits.extend(removed.iter().map(|node| Edit::RemoveNode(*node)));
    // A reconnection lands on the input the removed UiNode used to feed, which the
    // wires above just freed. One that wouldn't plug is left out: the canvas
    // proposes them by the UiNodes' first main pins, whatever their types.
    edits.extend(
        (reconnections.iter())
            .filter(|reconnection| {
                (document.compute_plug(reconnection.from, reconnection.to))
                    .verify_plugs_or_unknown()
                    .is_ok()
            })
            .map(|reconnection| Edit::AddWire {
                wire: *reconnection,
                conversion: document.conversion_on_plugging(*reconnection),
            }),
    );
    edits
}

/// The edits dropping the UiNodes `removed` from the sources of every filter
/// of their scenes, of the UiNodes that stay: a filter naming a source gone
/// would pass no particle, while the Inspector, listing the scene's sources,
/// would show it as passing every one.
fn filters_naming_none_of(document: &Document, removed: &[NodeId]) -> Vec<Edit> {
    let scenes: BTreeSet<SceneId> = (removed.iter())
        .filter_map(|node| document.scene_of(*node))
        .collect();
    let mut edits = Vec::new();
    for scene in scenes {
        let Some(graph) = document.scene_graph(scene) else {
            continue;
        };
        for (id, node) in graph.nodes() {
            let filter = node.payload.node.filter();
            if removed.contains(&id)
                || !filter.sources.iter().any(|source| removed.contains(source))
            {
                continue;
            }
            let mut filter = filter.clone();
            filter.sources.retain(|source| !removed.contains(source));
            edits.push(Edit::SetFilter { id, filter });
        }
    }
    edits
}

/// Why a UiNode playing a part of its scene's archetype stays, after "is".
pub const PLAYS_A_PART: &str = "one of the scene's main inputs and outputs, which stay: make another scene from another template instead";

/// Whether the UiNode `node` is in `document` and plays no part of its
/// graph's archetype (`UiNodeKind::is_locked`).
fn is_removable(document: &Document, node: NodeId) -> bool {
    (document.node(node)).is_some_and(|placed| !placed.payload.node.kind().is_locked())
}

/// Unavailable when `nodes` holds UiNodes still in the document, all of them
/// playing their scene's part.
fn require_some_unlocked<'a>(
    ctx: &CommandContext,
    nodes: impl IntoIterator<Item = &'a NodeId>,
) -> Availability {
    let mut any_present = false;
    for node in nodes {
        if is_removable(ctx.document, *node) {
            return Availability::Available;
        }
        any_present |= ctx.document.contains(*node);
    }
    if any_present {
        Availability::unavailable(format!("these nodes are each {PLAYS_A_PART}"))
    } else {
        Availability::Available
    }
}

/// Unavailable when one of `nodes` plays its scene's part: reconnections worked out
/// over it, as if it went, would be wrong.
fn require_none_locked<'a>(
    ctx: &CommandContext,
    nodes: impl IntoIterator<Item = &'a NodeId>,
) -> Availability {
    let locked = (nodes.into_iter())
        .find(|node| ctx.document.contains(**node) && !is_removable(ctx.document, **node));
    match locked {
        Some(node) => Availability::unavailable(format!("node {node} is {PLAYS_A_PART}")),
        None => Availability::Available,
    }
}

/// Available while any of the UiNodes `nodes` is still on a canvas:
/// copying, cutting or duplicating what is left is still what was meant.
fn require_some_nodes(ctx: &CommandContext, nodes: &BTreeSet<NodeId>) -> Availability {
    if nodes.is_empty() {
        Availability::nothing_to_do("no node is selected - select one first")
    } else if nodes.iter().any(|node| ctx.document.node(*node).is_some()) {
        Availability::Available
    } else {
        require_canvas_nodes(ctx, nodes)
    }
}

/// Available while the UiNode `node` draws a Bundle pin at `slot` on `side`:
/// what splits or recomposes.
fn require_bundle_pin(
    ctx: &CommandContext,
    node: NodeId,
    side: Side,
    slot: &SlotPath,
) -> Availability {
    let Some(placed) = ctx.document.node(node) else {
        return require_nodes(ctx, [&node]);
    };
    match placed.payload.derived().pin_type_at(side, slot) {
        None => Availability::unavailable(format!(
            "node {node} draws no {side} pin \"{slot}\" - split the Bundle holding it first"
        )),
        Some(slot_type) if !matches!(slot_type, SlotType::Bundle { .. }) => {
            Availability::unavailable(format!(
                "pin \"{slot}\" is a {slot_type}, not a Bundle: only a Bundle has members"
            ))
        }
        Some(_) => Availability::Available,
    }
}

/// Available only while the wire is still there.
fn require_wire(ctx: &CommandContext, wire: Wire<NodeId>) -> Availability {
    if ctx.document.shows_wire(wire) {
        Availability::Available
    } else {
        Availability::unavailable("that wire is no longer in the graph")
    }
}

/// `node`, or else the one UiNode selected, alone: what a command acting on
/// a UiNode acts on when it is not named.
pub(in crate::command) fn node_or_selected(
    ctx: &CommandContext,
    node: Option<NodeId>,
) -> Option<NodeId> {
    node.or_else(|| {
        let selection = ctx.node_graph.canvas_selection(ctx.document)?;
        match (selection.nodes.len(), selection.wires.is_empty()) {
            (1, true) => selection.nodes.first().copied(),
            _ => None,
        }
    })
}

/// The UiNode a command acting on `node`, or else the one selected, acts
/// on, and what it is; why it cannot run when there is none or it is gone.
pub(in crate::command) fn available_node<'a>(
    ctx: &'a CommandContext,
    node: Option<NodeId>,
) -> Result<(NodeId, &'a UiNodeKind), Availability> {
    let Some(id) = node_or_selected(ctx, node) else {
        return Err(Availability::nothing_to_do(
            "no node is selected - click a node, or pass `node`",
        ));
    };
    match ctx.document.node(id) {
        Some(node) => Ok((id, node.payload.node.kind())),
        None => Err(require_nodes(ctx, [&id])),
    }
}

/// Replaces the UiNode `node`, or else the one selected, by what `convert`
/// makes of its kind, given the ids its scene's inputs and outputs take:
/// an internal error when that is nothing, which availability refuses.
fn convert_node(
    ctx: &mut CommandContext,
    node: Option<NodeId>,
    convert: impl FnOnce(&UiNodeKind, &[SlotId]) -> Option<UiNodeKind>,
) -> utils::Result<()> {
    let id = node_or_selected(ctx, node)
        .internal_context("converting no node, which availability refuses")?;
    let scene = ctx
        .document
        .scene_of(id)
        .with_internal_context(|| format!("converting node {id}, which is in no scene"))?;
    let taken = ctx.document.slot_ids_in(scene);
    edit_kind(ctx, id, "converting", |kind| {
        *kind = convert(kind, &taken)
            .with_internal_context(|| format!("converting node {id}, which does not convert so"))?;
        Ok(())
    })
}

/// The UiNode `node` and the editing spec of what it gives
/// (`UiNodeKind::editing_spec`); why a command setting it cannot run when it
/// is gone or holds none.
pub(in crate::command) fn available_editing_spec<'a>(
    ctx: &'a CommandContext,
    node: NodeId,
) -> Result<(NodeId, &'a EditingSpec), Availability> {
    let (id, kind) = available_node(ctx, Some(node))?;
    kind.editing_spec().map(|spec| (id, spec)).ok_or_else(|| {
        Availability::unavailable(format!(
            "node {id} holds no value: only a Value node, or an Input node of a value, does"
        ))
    })
}

/// Sets the kind of the UiNode `node` to what `edit` makes of it: what a
/// command editing a field of a UiNode's kind does. `what` says what the
/// command was doing, for the error of a UiNode gone.
pub(in crate::command) fn edit_kind(
    ctx: &mut CommandContext,
    node: NodeId,
    what: &str,
    edit: impl FnOnce(&mut UiNodeKind) -> utils::Result<()>,
) -> utils::Result<()> {
    let mut kind = ctx
        .document
        .node(node)
        .with_internal_context(|| format!("{what} of node {node}, which is gone"))?
        .payload
        .node
        .kind()
        .clone();
    edit(&mut kind)?;
    ctx.apply(Edit::SetKind {
        id: node,
        kind: kind.to_stored(),
    })
}

/// The edits that put the UiNode `node` into `wire`: `output` feeds the
/// wire's target instead, and the wire's source feeds `input`.
fn into_wire_edits(
    document: &Document,
    wire: Wire<NodeId>,
    node: NodeId,
    input: InputId,
    output: OutputId,
) -> Vec<Edit> {
    // The old wire's input is rewired from the UiNode, which takes the old
    // source in turn.
    let out_of_node = Wire {
        from: OutPin { node, output },
        to: wire.to,
    };
    let into_node = Wire {
        from: wire.from,
        to: InPin { node, input },
    };
    [out_of_node, into_node]
        .into_iter()
        .flat_map(|connecting| connect_edits(document, connecting))
        .collect()
}

/// Available only while `node` is in the document and places a scene: what renders, and outputs
/// what others read, at a resolution and baked or not.
fn require_scene_node(ctx: &CommandContext, node: NodeId) -> Availability {
    let Some(placed) = ctx.document.node(node) else {
        return require_nodes(ctx, [&node]);
    };
    if placed.payload.node.kind().scene().is_none() {
        return Availability::unavailable(format!(
            "node {node} places no scene: only a node placing one renders at a resolution of its own, or outputs what others read baked"
        ));
    }
    Availability::Available
}
