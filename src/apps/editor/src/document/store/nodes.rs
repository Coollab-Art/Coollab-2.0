use super::{
    AUTHORED, NODES, PIN_VALUES, POS, SPLIT_PINS, child_map, from_loro, scene_child, to_loro,
};
use crate::document::{AuthoredNode, NodeId, PinAddress, SceneId};
use egui::Pos2;
use egui_noodle::InputId;
use loro::{Container, LoroDoc, LoroMap, ValueOrContainer};
use serde::Deserialize;
use slots::prelude::Value;
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A UiNode as the document holds it.
#[derive(Deserialize)]
pub(in crate::document) struct StoredNode {
    pub authored: AuthoredNode,
    pub pos: Pos2,
    pub pin_values: BTreeMap<InputId, Value>,
    /// By `PinAddress::key`: read with [`Self::split_pins`].
    split_pins: BTreeMap<String, bool>,
}

impl StoredNode {
    pub fn split_pins(&self) -> Result<BTreeSet<PinAddress>> {
        self.split_pins
            .keys()
            .map(|key| PinAddress::from_key(key))
            .collect()
    }
}

pub(in crate::document) fn insert_node(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    authored: &AuthoredNode,
    pos: Pos2,
) -> Result<()> {
    let node = scene_child(doc, scene, NODES)?
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a node to the document")?;
    write_authored(&node, authored)?;
    write_pos(&node, pos)?;
    node.insert_container(PIN_VALUES, LoroMap::new())
        .internal_context("could not write a node's pin values")?;
    node.insert_container(SPLIT_PINS, LoroMap::new())
        .internal_context("could not write a node's split pins")?;
    Ok(())
}

pub(in crate::document) fn remove_node(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<()> {
    scene_child(doc, scene, NODES)?
        .delete(&id.to_string())
        .internal_context("could not remove a node from the document")
}

pub(in crate::document) fn set_pos(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    pos: Pos2,
) -> Result<()> {
    write_pos(&node(doc, scene, id)?, pos)
}

pub(in crate::document) fn set_authored(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    authored: &AuthoredNode,
) -> Result<()> {
    write_authored(&node(doc, scene, id)?, authored)
}

pub(in crate::document) fn set_pin_value(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    input: InputId,
    value: Option<&Value>,
) -> Result<()> {
    let values = child_map(&node(doc, scene, id)?, PIN_VALUES)
        .internal_context("a node in the document has no pin values")?;
    write_pin_value(&values, input, value)
}

/// Splits `pin`, or with `split` false, recomposes it.
pub(in crate::document) fn set_split(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    pin: &PinAddress,
    split: bool,
) -> Result<()> {
    let splits = child_map(&node(doc, scene, id)?, SPLIT_PINS)
        .internal_context("a node in the document has no split pins")?;
    let key = pin.key();
    match split {
        true => splits.insert(&key, true),
        false => splits.delete(&key),
    }
    .internal_context("could not write whether a pin is split")
}

/// The UiNode `node` of the graph scene `scene`, as `scenes` reads it: `None`
/// once it is not there.
pub(in crate::document) fn node_read(
    doc: &LoroDoc,
    scene: SceneId,
    node: NodeId,
) -> Result<Option<serde_json::Value>> {
    match scene_child(doc, scene, NODES)?.get(&node.to_string()) {
        Some(ValueOrContainer::Container(Container::Map(map))) => {
            Ok(Some(from_loro(map.get_deep_value())?))
        }
        Some(_) => Err(internal_error!("node {node} in the document is not a map")),
        None => Ok(None),
    }
}

pub(in crate::document) fn parse_node(node: serde_json::Value) -> Result<StoredNode> {
    serde_json::from_value(node).internal_context("a node in the document is malformed")
}

fn node(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<LoroMap> {
    child_map(&scene_child(doc, scene, NODES)?, &id.to_string())
        .with_internal_context(|| format!("node {id} is not in scene {scene}"))
}

fn write_authored(node: &LoroMap, authored: &AuthoredNode) -> Result<()> {
    node.insert(AUTHORED, to_loro(authored)?)
        .internal_context("could not write a node")
}

fn write_pos(node: &LoroMap, pos: Pos2) -> Result<()> {
    node.insert(POS, to_loro(&pos)?)
        .internal_context("could not write a node's position")
}

/// `None` puts the pin back to its default.
fn write_pin_value(values: &LoroMap, input: InputId, value: Option<&Value>) -> Result<()> {
    let key = input.0.to_string();
    match value {
        Some(value) => values.insert(&key, to_loro(value)?),
        None => values.delete(&key),
    }
    .internal_context("could not write a pin value")
}
