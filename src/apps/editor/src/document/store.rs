//! How the document is laid out in its `LoroDoc`: a map of nodes keyed by
//! id, each a map of what was authored, its position and - created with the
//! node, so two peers' first values on it can't overwrite each other - a map
//! of its pin values; and a map of wires keyed by the input they plug into,
//! which holds one. See `207-Project Document and Sync.md`.

use super::{AuthoredNode, NodeId};
use egui::Pos2;
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use loro::{Container, Frontiers, LoroDoc, LoroMap, LoroValue, PeerID, ValueOrContainer};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result, ResultExt};
use values::prelude::Value;

const NODES: &str = "nodes";
const WIRES: &str = "wires";
const AUTHORED: &str = "authored";
const POS: &str = "pos";
const PIN_VALUES: &str = "pin_values";

/// A node as the document holds it.
#[derive(Deserialize)]
pub(super) struct StoredNode {
    pub authored: AuthoredNode,
    #[serde(deserialize_with = "deserialize_pos")]
    pub pos: Pos2,
    #[serde(deserialize_with = "deserialize_pin_values")]
    pub pin_values: BTreeMap<InputId, Value>,
}

/// Where a wire comes from. Ids are written as decimal strings: an id is a
/// 64-bit hash, which a Loro integer (signed) can't hold.
#[derive(Serialize, Deserialize)]
struct WireSource {
    node: String,
    output: String,
}

pub(super) fn insert_node(
    doc: &LoroDoc,
    id: NodeId,
    authored: &AuthoredNode,
    pin_values: &BTreeMap<InputId, Value>,
    pos: Pos2,
) -> Result<()> {
    let node = doc
        .get_map(NODES)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a node to the document")?;
    node.insert(AUTHORED, to_loro(authored)?)
        .internal_context("could not write a node")?;
    node.insert(POS, to_loro(&[pos.x, pos.y])?)
        .internal_context("could not write a node's position")?;
    let values = node
        .insert_container(PIN_VALUES, LoroMap::new())
        .internal_context("could not write a node's pin values")?;
    for (input, value) in pin_values {
        values
            .insert(&input.0.to_string(), to_loro(value)?)
            .internal_context("could not write a pin value")?;
    }
    Ok(())
}

pub(super) fn remove_node(doc: &LoroDoc, id: NodeId) -> Result<()> {
    doc.get_map(NODES)
        .delete(&id.to_string())
        .internal_context("could not remove a node from the document")
}

pub(super) fn set_pos(doc: &LoroDoc, id: NodeId, pos: Pos2) -> Result<()> {
    node(doc, id)?
        .insert(POS, to_loro(&[pos.x, pos.y])?)
        .internal_context("could not write a node's position")
}

pub(super) fn set_authored(doc: &LoroDoc, id: NodeId, authored: &AuthoredNode) -> Result<()> {
    node(doc, id)?
        .insert(AUTHORED, to_loro(authored)?)
        .internal_context("could not write a node")
}

pub(super) fn set_pin_value(
    doc: &LoroDoc,
    id: NodeId,
    input: InputId,
    value: Option<&Value>,
) -> Result<()> {
    let values = child_map(&node(doc, id)?, PIN_VALUES)
        .internal_context("a node in the document has no pin values")?;
    let key = input.0.to_string();
    match value {
        Some(value) => values.insert(&key, to_loro(value)?),
        None => values.delete(&key),
    }
    .internal_context("could not write a pin value")
}

pub(super) fn add_wire(doc: &LoroDoc, wire: Wire<NodeId>) -> Result<()> {
    let source = WireSource {
        node: wire.from.node.to_string(),
        output: wire.from.output.0.to_string(),
    };
    doc.get_map(WIRES)
        .insert(&wire_key(wire.to), to_loro(&source)?)
        .internal_context("could not add a wire to the document")
}

pub(super) fn remove_wire(doc: &LoroDoc, wire: Wire<NodeId>) -> Result<()> {
    doc.get_map(WIRES)
        .delete(&wire_key(wire.to))
        .internal_context("could not remove a wire from the document")
}

/// Every node, unparsed: comparing it with what was projected last tells
/// whether it changed, without parsing it.
pub(super) fn nodes(doc: &LoroDoc) -> Result<BTreeMap<NodeId, serde_json::Value>> {
    let nodes: BTreeMap<String, serde_json::Value> =
        from_loro(doc.get_map(NODES).get_deep_value())?;
    nodes
        .into_iter()
        .map(|(id, node)| Ok((id.parse()?, node)))
        .collect()
}

pub(super) fn parse_node(node: serde_json::Value) -> Result<StoredNode> {
    serde_json::from_value(node).internal_context("a node in the document is malformed")
}

/// Every wire, those whose nodes are gone included, for the caller to leave
/// out.
pub(super) fn wires(doc: &LoroDoc) -> Result<BTreeSet<Wire<NodeId>>> {
    let wires: BTreeMap<String, WireSource> = from_loro(doc.get_map(WIRES).get_deep_value())?;
    wires
        .into_iter()
        .map(|(key, source)| {
            let (to_node, input) = key
                .split_once('/')
                .internal_context("a wire in the document is not keyed by its input")?;
            Ok(Wire {
                from: OutPin {
                    node: source.node.parse()?,
                    output: OutputId(parse_id(&source.output)?),
                },
                to: InPin {
                    node: to_node.parse()?,
                    input: InputId(parse_id(input)?),
                },
            })
        })
        .collect()
}

/// After an undo: puts back every field the undo changed although another
/// peer was the last to write it before - an undo reverts my own work, never
/// a teammate's newer one. Loro's undo alone writes my old value over it.
/// See `209-Undo Scope and Drag Preview.md`.
pub(super) fn keep_others_changes(doc: &LoroDoc, before: &Frontiers) -> Result<()> {
    let old = doc
        .fork_at(before)
        .internal_context("could not read the document as it was before the undo")?;
    let me = doc.peer_id();
    let (old_nodes, nodes) = (old.get_map(NODES), doc.get_map(NODES));
    for id in old_nodes.keys() {
        // A node the undo deleted loses a teammate's changes to it with it:
        // accepted, see 209.
        let (Some(old_node), Some(node)) = (child_map(&old_nodes, &id), child_map(&nodes, &id))
        else {
            continue;
        };
        for field in [AUTHORED, POS] {
            keep_other_change(&old_node, &node, field, me)?;
        }
        if let (Some(old_values), Some(values)) = (
            child_map(&old_node, PIN_VALUES),
            child_map(&node, PIN_VALUES),
        ) {
            keep_other_changes_in(&old_values, &values, me)?;
        }
    }
    keep_other_changes_in(&old.get_map(WIRES), &doc.get_map(WIRES), me)
}

fn keep_other_changes_in(old: &LoroMap, map: &LoroMap, me: PeerID) -> Result<()> {
    let keys: BTreeSet<String> = old
        .keys()
        .chain(map.keys())
        .map(|key| key.to_string())
        .collect();
    for key in keys {
        keep_other_change(old, map, &key, me)?;
    }
    Ok(())
}

fn keep_other_change(old: &LoroMap, map: &LoroMap, key: &str, me: PeerID) -> Result<()> {
    if old.get_last_editor(key).is_none_or(|editor| editor == me) {
        return Ok(());
    }
    let value_of = |entry: Option<ValueOrContainer>| match entry {
        Some(ValueOrContainer::Value(value)) => Some(value),
        _ => None,
    };
    let old_value = value_of(old.get(key));
    if old_value == value_of(map.get(key)) {
        return Ok(());
    }
    match old_value {
        Some(value) => map.insert(key, value),
        None => map.delete(key),
    }
    .internal_context("could not keep a teammate's change through an undo")
}

fn node(doc: &LoroDoc, id: NodeId) -> Result<LoroMap> {
    child_map(&doc.get_map(NODES), &id.to_string())
        .with_internal_context(|| format!("node {id} is not in the document"))
}

fn child_map(map: &LoroMap, key: &str) -> Option<LoroMap> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::Map(child)) => Some(child),
        _ => None,
    }
}

fn wire_key(to: InPin<NodeId>) -> String {
    format!("{}/{}", to.node, to.input.0)
}

fn parse_id(id: &str) -> Result<u64> {
    id.parse()
        .with_internal_context(|| format!("'{id}' in the document is not an id"))
}

fn deserialize_pos<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Pos2, D::Error> {
    let [x, y] = <[f32; 2]>::deserialize(deserializer)?;
    Ok(Pos2::new(x, y))
}

fn deserialize_pin_values<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<BTreeMap<InputId, Value>, D::Error> {
    BTreeMap::<String, Value>::deserialize(deserializer)?
        .into_iter()
        .map(|(input, value)| {
            let input = input.parse().map_err(serde::de::Error::custom)?;
            Ok((InputId(input), value))
        })
        .collect()
}

/// A typed value as a Loro value, through JSON: `LoroValue`'s human-readable
/// serde form is plain JSON.
fn to_loro<T: Serialize>(value: &T) -> Result<LoroValue> {
    let json =
        serde_json::to_value(value).internal_context("could not serialize for the document")?;
    serde_json::from_value(json).internal_context("could not convert for the document")
}

fn from_loro<T: DeserializeOwned>(value: LoroValue) -> Result<T> {
    let json = serde_json::to_value(value).internal_context("could not read the document")?;
    serde_json::from_value(json).internal_context("the document holds something unexpected")
}
