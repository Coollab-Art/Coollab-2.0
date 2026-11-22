use super::{
    ENABLED, FILTER, KIND_VARIANT, NODE_KIND, NODES, PIN_VALUES, POS, SPLIT_PINS, child_map,
    from_loro, scene_child, to_loro,
};
use crate::document::{NodeId, PinAddress, SceneId, UiNodeKind};
use compiler::particles::ParticleFilter;
use egui::Pos2;
use egui_noodle::InputId;
use loro::{Container, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use serde::{Deserialize, Deserializer, Serialize};
use slots::prelude::Value;
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A UiNode as the document holds it.
#[derive(Deserialize)]
pub(in crate::document) struct StoredNode {
    #[serde(deserialize_with = "deserialize_stored_kind")]
    pub kind: UiNodeKind,
    pub pos: Pos2,
    pub pin_values: BTreeMap<InputId, Value>,
    /// By `PinAddress::key`: read with [`Self::split_pins`].
    split_pins: BTreeMap<String, bool>,
    pub enabled: bool,
    #[serde(deserialize_with = "deserialize_filter")]
    pub filter: ParticleFilter,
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
    kind: &UiNodeKind,
    pos: Pos2,
) -> Result<()> {
    let node = scene_child(doc, scene, NODES)?
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a node to the document")?;
    write_kind(&node, kind)?;
    write_pos(&node, pos)?;
    node.insert_container(PIN_VALUES, LoroMap::new())
        .internal_context("could not write a node's pin values")?;
    node.insert_container(SPLIT_PINS, LoroMap::new())
        .internal_context("could not write a node's split pins")?;
    write_enabled(&node, true)?;
    write_filter(&node, &ParticleFilter::default())
}

pub(in crate::document) fn set_enabled(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    enabled: bool,
) -> Result<()> {
    write_enabled(&node(doc, scene, id)?, enabled)
}

pub(in crate::document) fn set_filter(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    filter: &ParticleFilter,
) -> Result<()> {
    write_filter(&node(doc, scene, id)?, filter)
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

pub(in crate::document) fn set_kind(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    kind: &UiNodeKind,
) -> Result<()> {
    write_kind(&node(doc, scene, id)?, kind)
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

/// The UiNode `node` of the authored scene `scene`, as `scenes` reads it: `None`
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

/// A UiNode as [`node_read`] gives it.
pub(in crate::document) fn parse_node(node: serde_json::Value) -> Result<StoredNode> {
    serde_json::from_value(node).internal_context("a node in the document is malformed")
}

fn node(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<LoroMap> {
    child_map(&scene_child(doc, scene, NODES)?, &id.to_string())
        .with_internal_context(|| format!("node {id} is not in scene {scene}"))
}

/// `kind` as a map of its variant, under [`KIND_VARIANT`], and of each of its
/// fields, writing only the fields that changed: two peers editing two fields
/// of one UiNode both keep theirs.
fn write_kind(node: &LoroMap, kind: &UiNodeKind) -> Result<()> {
    let (variant, fields) = kind_fields(kind)?;
    let map = match child_map(node, NODE_KIND) {
        Some(map) => map,
        None => node
            .insert_container(NODE_KIND, LoroMap::new())
            .internal_context("could not write a node")?,
    };
    let mut written: Vec<(String, LoroValue)> = vec![(KIND_VARIANT.to_owned(), variant.into())];
    for (key, value) in fields {
        written.push((key, to_loro(&value)?));
    }
    for (key, value) in &written {
        let unchanged =
            matches!(map.get(key), Some(ValueOrContainer::Value(held)) if held == *value);
        if !unchanged {
            map.insert(key, value.clone())
                .internal_context("could not write a node")?;
        }
    }
    let gone: Vec<String> = map
        .keys()
        .map(|key| key.to_string())
        .filter(|key| !written.iter().any(|(written, _)| written == key))
        .collect();
    for key in gone {
        map.delete(&key)
            .internal_context("could not write a node")?;
    }
    Ok(())
}

/// The name of `kind`'s variant, and its fields.
fn kind_fields(kind: &UiNodeKind) -> Result<(String, serde_json::Map<String, serde_json::Value>)> {
    let serde_json::Value::Object(variant) =
        serde_json::to_value(kind).internal_context("could not serialize a node's kind")?
    else {
        return Err(internal_error!("a node's kind does not serialize as a map"));
    };
    let mut variant = variant.into_iter();
    let (Some((name, serde_json::Value::Object(fields))), None) = (variant.next(), variant.next())
    else {
        return Err(internal_error!(
            "a node's kind does not serialize as one variant of fields"
        ));
    };
    Ok((name, fields))
}

/// What [`write_kind`] wrote, as `UiNodeKind` deserializes: `{"Scene": {..}}`.
fn kind_from_stored(stored: serde_json::Value) -> serde_json::Result<UiNodeKind> {
    let serde_json::Value::Object(mut fields) = stored else {
        return Err(serde::de::Error::custom("a node's kind is no map"));
    };
    let Some(serde_json::Value::String(variant)) = fields.remove(KIND_VARIANT) else {
        return Err(serde::de::Error::custom(
            "a node's kind names its variant by no text",
        ));
    };
    serde_json::from_value(serde_json::Value::Object(
        [(variant, serde_json::Value::Object(fields))]
            .into_iter()
            .collect(),
    ))
}

fn deserialize_stored_kind<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<UiNodeKind, D::Error> {
    let stored = serde_json::Value::deserialize(deserializer)?;
    kind_from_stored(stored).map_err(serde::de::Error::custom)
}

/// The kind `stored` holds - [`write_kind`]'s map, as Loro reads it - its
/// field `key` set to `value`: what one side of a conflict on that field
/// makes of it.
pub(in crate::document) fn kind_with_field(
    stored: LoroValue,
    key: &str,
    value: LoroValue,
) -> Result<UiNodeKind> {
    let mut fields: serde_json::Map<String, serde_json::Value> = from_loro(stored)?;
    match value {
        LoroValue::Null => fields.remove(key),
        value => fields.insert(key.to_owned(), from_loro(value)?),
    };
    kind_from_stored(serde_json::Value::Object(fields))
        .internal_context("a node's kind in the document is malformed")
}

fn write_enabled(node: &LoroMap, enabled: bool) -> Result<()> {
    node.insert(ENABLED, enabled)
        .internal_context("could not write whether a node is enabled")
}

/// A filter as the document holds it: its sources by their ids' text, since a number in the
/// document is a float, which a 64-bit id does not survive.
#[derive(Serialize, Deserialize)]
struct StoredFilter {
    sources: Vec<String>,
    condition: Option<String>,
}

/// Written whole: an edit of it carries the whole filter.
fn write_filter(node: &LoroMap, filter: &ParticleFilter) -> Result<()> {
    let stored = StoredFilter {
        sources: filter.sources.iter().map(NodeId::to_string).collect(),
        condition: filter.condition.clone(),
    };
    node.insert(FILTER, to_loro(&stored)?)
        .internal_context("could not write a node's filter")
}

/// The filter [`write_filter`] wrote, as Loro reads it.
pub(in crate::document) fn filter_from_loro(value: LoroValue) -> Result<ParticleFilter> {
    filter_from_stored(from_loro(value)?)
}

fn filter_from_stored(stored: StoredFilter) -> Result<ParticleFilter> {
    Ok(ParticleFilter {
        sources: (stored.sources.iter())
            .map(|source| {
                (source.parse())
                    .ok()
                    .with_internal_context(|| format!("a filter's source `{source}` is no node id"))
            })
            .collect::<Result<_>>()?,
        condition: stored.condition,
    })
}

fn deserialize_filter<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<ParticleFilter, D::Error> {
    filter_from_stored(StoredFilter::deserialize(deserializer)?).map_err(serde::de::Error::custom)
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
