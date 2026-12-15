use super::bands::{read_bands, write_bands};
use super::{
    BAKE_SETTING, BAND_ORDER, BANDS, ENABLED, FILTER, KIND_VARIANT, NODE_KIND, NODES, OWNED,
    OWNED_ID, OWNED_OUTPUT, OWNER, POS, RESOLUTION_SCALE, SLOT_VALUES, SPLIT_PINS, TABLES,
    TableFields, VALUES_SET_BY_OWNER, child_map, child_map_or_inserted, from_loro, scene_child,
    to_loro,
};
use crate::document::{AuthoredId, PinAddress, QualityTrade, SceneId, UiNodeKind};
use compiler::BakeSetting;
use compiler::particles::ParticleFilter;
use coollab_formats::ui_graph::Owner;
use egui::Pos2;
use egui_noodle::{InputId, OutputId};
use loro::{Container, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use serde::{Deserialize, Deserializer};
use slots::SlotPath;
use slots::prelude::Value;
use slots::{ResolutionScale, SlotId};
use std::collections::{BTreeMap, BTreeSet};
use table::AuthoredTable;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A UiNode as the document holds it.
#[derive(Deserialize)]
pub(in crate::document) struct StoredNode {
    #[serde(deserialize_with = "deserialize_stored_kind")]
    pub kind: UiNodeKind,
    /// None nested in its owner ([`StoredOwned`]), which gives it its own.
    #[serde(default)]
    pub pos: Pos2,
    #[serde(rename = "pin_values")]
    pub slot_values: BTreeMap<InputId, Value>,
    /// By `PinAddress::key`: read with [`Self::split_pins`].
    split_pins: BTreeMap<String, bool>,
    /// By `SlotPath`: read with [`Self::take_tables`].
    tables: BTreeMap<String, TableFields>,
    pub enabled: bool,
    pub filter: ParticleFilter<AuthoredId>,
    pub owner: Option<Owner>,
    pub values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
    /// Under the keys [`RESOLUTION_SCALE`] and [`BAKE_SETTING`], each written alone.
    #[serde(flatten)]
    pub quality: QualityTrade,
    /// The UiNodes it owns as the functions of its inputs, by input ([`OWNED`]). A document of
    /// format 13 or older holds them as UiNodes of their own, each with its owner and a wire.
    #[serde(default)]
    pub owned: BTreeMap<SlotId, StoredOwned>,
}

/// A UiNode its owner holds as the function of one of its inputs ([`OWNED`]).
pub(in crate::document) struct StoredOwned {
    pub id: AuthoredId,
    /// Its output feeding its owner's input, an `OutputId`'s number, as a wire stores it.
    pub output: String,
    pub node: StoredNode,
}

/// Its own keys taken out of the map, the rest read as a [`StoredNode`] - not with
/// `serde(flatten)`, through which a map keyed by numbers (its slot values) no longer reads.
impl<'de> Deserialize<'de> for StoredOwned {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let mut map = serde_json::Map::<String, serde_json::Value>::deserialize(deserializer)?;
        let mut take = |key: &str| {
            map.remove(key)
                .ok_or_else(|| D::Error::custom(format!("a nested node holds no {key}")))
        };
        let id = serde_json::from_value(take(OWNED_ID)?).map_err(D::Error::custom)?;
        let output = serde_json::from_value(take(OWNED_OUTPUT)?).map_err(D::Error::custom)?;
        let node =
            serde_json::from_value(serde_json::Value::Object(map)).map_err(D::Error::custom)?;
        Ok(Self { id, output, node })
    }
}

impl StoredNode {
    pub fn split_pins(&self) -> Result<BTreeSet<PinAddress>> {
        self.split_pins
            .keys()
            .map(|key| PinAddress::from_key(key))
            .collect()
    }

    /// The tables it holds for its unwired Table inputs, by input, leaving it none.
    pub fn take_tables(&mut self) -> Result<BTreeMap<SlotPath, AuthoredTable>> {
        std::mem::take(&mut self.tables)
            .into_iter()
            .map(|(slot, table)| Ok((SlotPath::parse(&slot)?, table.read()?)))
            .collect()
    }
}

pub(in crate::document) fn insert_node(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    kind: &UiNodeKind,
    pos: Pos2,
) -> Result<()> {
    let node = scene_child(doc, scene, NODES)?
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a node to the document")?;
    write_kind(&node, kind)?;
    write_pos(&node, pos)?;
    node.insert_container(SLOT_VALUES, LoroMap::new())
        .internal_context("could not write a node's slot values")?;
    node.insert_container(SPLIT_PINS, LoroMap::new())
        .internal_context("could not write a node's split pins")?;
    node.insert_container(TABLES, LoroMap::new())
        .internal_context("could not write a node's tables")?;
    write_enabled(&node, true)?;
    write_filter(&node, &ParticleFilter::default())?;
    let quality = QualityTrade::default();
    write_resolution_scale(&node, quality.resolution_scale)?;
    write_bake(&node, quality.bake_setting)?;
    write_owner(&node, None, &BTreeMap::new())
}

/// Adds the UiNode `id`, of `kind`, as the function of the input `input` of `owner`, from its
/// output `output`: nested in its owner's map, which it goes with ([`OWNED`]).
#[expect(
    clippy::too_many_arguments,
    reason = "the fields of an owned UiNode, each its own"
)]
pub(in crate::document) fn insert_owned(
    doc: &LoroDoc,
    scene: SceneId,
    owner: AuthoredId,
    input: &SlotId,
    id: AuthoredId,
    output: OutputId,
    kind: &UiNodeKind,
    values_set_by_owner: &BTreeMap<SlotId, serde_json::Value>,
) -> Result<()> {
    let owned = child_map_or_inserted(&node(doc, scene, owner)?, OWNED)?;
    let node = owned
        .insert_container(input.as_str(), LoroMap::new())
        .internal_context("could not add an owned node to the document")?;
    node.insert(OWNED_ID, id.to_string())
        .internal_context("could not write an owned node's id")?;
    node.insert(OWNED_OUTPUT, output.0.to_string())
        .internal_context("could not write an owned node's output")?;
    write_kind(&node, kind)?;
    node.insert_container(SLOT_VALUES, LoroMap::new())
        .internal_context("could not write a node's slot values")?;
    node.insert_container(SPLIT_PINS, LoroMap::new())
        .internal_context("could not write a node's split pins")?;
    node.insert_container(TABLES, LoroMap::new())
        .internal_context("could not write a node's tables")?;
    write_enabled(&node, true)?;
    write_filter(&node, &ParticleFilter::default())?;
    let quality = QualityTrade::default();
    write_resolution_scale(&node, quality.resolution_scale)?;
    write_bake(&node, quality.bake_setting)?;
    node.insert(VALUES_SET_BY_OWNER, to_loro(values_set_by_owner)?)
        .internal_context("could not write the values a node's owner declares")?;
    Ok(())
}

pub(in crate::document) fn set_resolution_scale(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    scale: ResolutionScale,
) -> Result<()> {
    write_resolution_scale(&node(doc, scene, id)?, scale)
}

pub(in crate::document) fn set_bake(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    bake: BakeSetting,
) -> Result<()> {
    write_bake(&node(doc, scene, id)?, bake)
}

pub(in crate::document) fn set_owner(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    owner: Option<&Owner>,
    values_set_by_owner: &BTreeMap<SlotId, serde_json::Value>,
) -> Result<()> {
    write_owner(&node(doc, scene, id)?, owner, values_set_by_owner)
}

pub(in crate::document) fn set_enabled(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    enabled: bool,
) -> Result<()> {
    write_enabled(&node(doc, scene, id)?, enabled)
}

pub(in crate::document) fn set_filter(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    filter: &ParticleFilter<AuthoredId>,
) -> Result<()> {
    write_filter(&node(doc, scene, id)?, filter)
}

/// Removes the UiNode `id`, on the canvas or nested in its owner, with those it owns.
pub(in crate::document) fn remove_node(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
) -> Result<()> {
    let nodes = scene_child(doc, scene, NODES)?;
    if child_map(&nodes, &id.to_string()).is_some() {
        return nodes
            .delete(&id.to_string())
            .internal_context("could not remove a node from the document");
    }
    let (owned, input, _) = (find_owned(&nodes, id))
        .with_internal_context(|| format!("node {id} is not in scene {scene}"))?;
    owned
        .delete(&input)
        .internal_context("could not remove an owned node from the document")
}

pub(in crate::document) fn set_pos(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    pos: Pos2,
) -> Result<()> {
    write_pos(&node(doc, scene, id)?, pos)
}

pub(in crate::document) fn set_kind(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    kind: &UiNodeKind,
) -> Result<()> {
    write_kind(&node(doc, scene, id)?, kind)
}

pub(in crate::document) fn set_slot_value(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    input: InputId,
    value: Option<&Value>,
) -> Result<()> {
    let values = child_map(&node(doc, scene, id)?, SLOT_VALUES)
        .internal_context("a node in the document has no slot values")?;
    write_slot_value(&values, input, value)
}

/// Splits `pin`, or with `split` false, recomposes it.
pub(in crate::document) fn set_split(
    doc: &LoroDoc,
    scene: SceneId,
    id: AuthoredId,
    pin: &PinAddress,
    split: bool,
) -> Result<()> {
    let splits = child_map(&node(doc, scene, id)?, SPLIT_PINS)
        .internal_context("a node in the document has no split pins")?;
    let key = pin.key();
    if split {
        splits.insert(&key, true)
    } else {
        splits.delete(&key)
    }
    .internal_context("could not write whether a pin is split")
}

/// The UiNode `node` of the authored scene `scene`, as `scenes` reads it: `None`
/// once it is not there.
pub(in crate::document) fn node_read(
    doc: &LoroDoc,
    scene: SceneId,
    node: AuthoredId,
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

/// The map of the UiNode `id`: on the canvas, or nested in its owner ([`OWNED`]).
pub(super) fn node(doc: &LoroDoc, scene: SceneId, id: AuthoredId) -> Result<LoroMap> {
    let nodes = scene_child(doc, scene, NODES)?;
    (child_map(&nodes, &id.to_string()))
        .or_else(|| find_owned(&nodes, id).map(|(_, _, node)| node))
        .with_internal_context(|| format!("node {id} is not in scene {scene}"))
}

/// The UiNode `id` nested in another of `nodes`: the map of its owner's owned UiNodes, the input it
/// is held under there, and its own map.
fn find_owned(nodes: &LoroMap, id: AuthoredId) -> Option<(LoroMap, String, LoroMap)> {
    let wanted = id.to_string();
    let mut owners: Vec<LoroMap> = (nodes.keys())
        .filter_map(|key| child_map(nodes, &key))
        .collect();
    while let Some(owner) = owners.pop() {
        let Some(owned) = child_map(&owner, OWNED) else {
            continue;
        };
        let inputs: Vec<String> = owned.keys().map(|input| input.to_string()).collect();
        for input in inputs {
            let Some(node) = child_map(&owned, &input) else {
                continue;
            };
            let is_it = matches!(node.get(OWNED_ID),
                Some(ValueOrContainer::Value(LoroValue::String(held))) if *held == wanted);
            if is_it {
                return Some((owned, input, node));
            }
            owners.push(node);
        }
    }
    None
}

/// `kind` as a map of its variant, under [`KIND_VARIANT`], and of each of its
/// fields, writing only the fields that changed: two peers editing two fields
/// of one UiNode both keep theirs. An Audio Levels' bands are written apart ([`write_bands`]).
fn write_kind(node: &LoroMap, kind: &UiNodeKind) -> Result<()> {
    let (variant, mut fields) = kind_fields(kind)?;
    let map = match child_map(node, NODE_KIND) {
        Some(map) => map,
        None => node
            .insert_container(NODE_KIND, LoroMap::new())
            .internal_context("could not write a node")?,
    };
    let bands = if let UiNodeKind::AudioLevels(bands) = kind {
        fields.remove(BANDS);
        Some(bands.bands())
    } else {
        None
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
        .filter(|key| bands.is_none() || (key != BANDS && key != BAND_ORDER))
        .collect();
    for key in gone {
        map.delete(&key)
            .internal_context("could not write a node")?;
    }
    match bands {
        Some(bands) => write_bands(&map, bands),
        None => Ok(()),
    }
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
    if let Some(order) = fields.remove(BAND_ORDER) {
        let maps = fields.remove(BANDS).unwrap_or_default();
        let bands = read_bands(maps, order).map_err(serde::de::Error::custom)?;
        fields.insert(BANDS.to_owned(), serde_json::to_value(bands)?);
    }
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

fn write_resolution_scale(node: &LoroMap, scale: ResolutionScale) -> Result<()> {
    node.insert(RESOLUTION_SCALE, scale.get())
        .internal_context("could not write a node's resolution scale")
}

fn write_bake(node: &LoroMap, bake: BakeSetting) -> Result<()> {
    node.insert(BAKE_SETTING, to_loro(&bake)?)
        .internal_context("could not write a node's bake switch")
}

/// Written whole, with the values it declares: set together, when the UiNode is placed for its
/// owner, or taken from it.
fn write_owner(
    node: &LoroMap,
    owner: Option<&Owner>,
    values_set_by_owner: &BTreeMap<SlotId, serde_json::Value>,
) -> Result<()> {
    node.insert(OWNER, to_loro(&owner)?)
        .internal_context("could not write a node's owner")?;
    node.insert(VALUES_SET_BY_OWNER, to_loro(values_set_by_owner)?)
        .internal_context("could not write the values a node's owner declares")
}

/// Written whole: an edit of it carries the whole filter.
fn write_filter(node: &LoroMap, filter: &ParticleFilter<AuthoredId>) -> Result<()> {
    node.insert(FILTER, to_loro(filter)?)
        .internal_context("could not write a node's filter")
}

fn write_pos(node: &LoroMap, pos: Pos2) -> Result<()> {
    node.insert(POS, to_loro(&pos)?)
        .internal_context("could not write a node's position")
}

/// `None` puts the input back to its default.
fn write_slot_value(values: &LoroMap, input: InputId, value: Option<&Value>) -> Result<()> {
    let key = input.0.to_string();
    match value {
        Some(value) => values.insert(&key, to_loro(value)?),
        None => values.delete(&key),
    }
    .internal_context("could not write a slot value")
}
