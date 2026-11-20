use super::{
    KIND_VARIANT, NODE_KIND, NODES, PIN_VALUES, POS, SPLIT_PINS, child_map, from_loro, scene_child,
    to_loro,
};
use crate::document::{NodeId, PinAddress, SceneId, UiNodeKind, input_id};
use coollab_formats::OWN_VALUE_SLOT;
use egui::Pos2;
use egui_noodle::InputId;
use loro::{Container, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use serde::{Deserialize, Deserializer};
use slots::prelude::Value;
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A UiNode as the document holds it.
#[derive(Deserialize)]
pub(in crate::document) struct StoredNode {
    #[serde(rename = "authored", deserialize_with = "deserialize_stored_kind")]
    pub kind: UiNodeKind,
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

/// A node as [`node_read`] gives it. One saved when a Value's value and an
/// Input's default were in its editing spec reads with its spec made an
/// `EditingSpec` and that value set on its input `OWN_VALUE_SLOT`, unless one
/// is set there already.
pub(in crate::document) fn parse_node(mut node: serde_json::Value) -> Result<StoredNode> {
    let default = kind_fields_mut(node.get_mut(NODE_KIND)).and_then(migrate_legacy_editing_spec);
    if let (Some(default), Some(serde_json::Value::Object(pin_values))) =
        (default, node.get_mut(PIN_VALUES))
    {
        pin_values
            .entry(own_value_input().0.to_string())
            .or_insert(default);
    }
    serde_json::from_value(node).internal_context("a node in the document is malformed")
}

/// The fields of a stored kind: [`write_kind`]'s map, or the variant's
/// fields of one written as a single value.
fn kind_fields_mut(
    stored: Option<&mut serde_json::Value>,
) -> Option<&mut serde_json::Map<String, serde_json::Value>> {
    let serde_json::Value::Object(fields) = stored? else {
        return None;
    };
    if fields.contains_key(KIND_VARIANT) {
        return Some(fields);
    }
    match fields.values_mut().next()? {
        serde_json::Value::Object(variant_fields) => Some(variant_fields),
        _ => None,
    }
}

/// The input holding a Value's value or an Input's default.
fn own_value_input() -> InputId {
    input_id(OWN_VALUE_SLOT)
}

/// Makes an editing spec saved in the old form - `{"Number": {"default":
/// 0.5, "min": 0, "max": 1, "steps": null}}`, `null` for an image's - the
/// `EditingSpec` it reads as, and returns its default, as a `Value` in JSON
/// (`{"Number": 0.5}`); `None` for a spec of the current form, or a type
/// that held no default. A one-sided range is left out, as `EditingSpec`
/// takes both ends.
fn migrate_legacy_editing_spec(
    fields: &mut serde_json::Map<String, serde_json::Value>,
) -> Option<serde_json::Value> {
    use serde_json::{Value as Json, json};
    let spec = fields.get_mut("editing_spec")?;
    if spec.is_null() {
        *spec = json!({});
        return None;
    }
    let Json::Object(variants) = spec else {
        return None;
    };
    let (variant, legacy) = match variants.iter().next() {
        Some((variant, Json::Object(legacy)))
            if variants.len() == 1 && variant.starts_with(|first: char| first.is_uppercase()) =>
        {
            (variant.clone(), legacy.clone())
        }
        _ => return None,
    };
    let mut migrated = serde_json::Map::new();
    if let (Some(min), Some(max)) = (
        legacy.get("min").and_then(Json::as_f64),
        legacy.get("max").and_then(Json::as_f64),
    ) {
        migrated.insert("soft_range".to_owned(), json!({ "min": min, "max": max }));
    }
    if let Some(step) = legacy.get("steps").and_then(Json::as_f64) {
        migrated.insert("step".to_owned(), json!(step));
    }
    if let Some(options) = legacy.get("options") {
        migrated.insert("hint".to_owned(), json!({ "Options": options }));
    }
    *spec = Json::Object(migrated);
    let default = legacy.get("default")?;
    Some(json!({ variant: default }))
}

fn node(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<LoroMap> {
    child_map(&scene_child(doc, scene, NODES)?, &id.to_string())
        .with_internal_context(|| format!("node {id} is not in scene {scene}"))
}

/// `kind` as a map of its variant, under [`KIND_VARIANT`], and of each of its fields,
/// writing only the fields that changed: two peers editing two fields of one
/// UiNode both keep theirs. One written as a single value, before kinds were
/// maps, becomes a map.
fn write_kind(node: &LoroMap, kind: &UiNodeKind) -> Result<()> {
    let (variant, fields) = kind_fields(kind)?;
    let map = match child_map(node, NODE_KIND) {
        Some(map) => map,
        None => node
            .insert_container(NODE_KIND, LoroMap::new())
            .internal_context("could not write a node")?,
    };
    keep_legacy_default(node, &map)?;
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
/// One written before kinds were maps is that already. An editing spec of
/// the old form reads as the current one, its default dropped: only
/// [`parse_node`], which sees the node's values, keeps it.
fn kind_from_stored(mut stored: serde_json::Value) -> serde_json::Result<UiNodeKind> {
    if let Some(fields) = kind_fields_mut(Some(&mut stored)) {
        migrate_legacy_editing_spec(fields);
    }
    match stored {
        serde_json::Value::Object(mut fields) if fields.contains_key(KIND_VARIANT) => {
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
        stored => serde_json::from_value(stored),
    }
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

fn write_pos(node: &LoroMap, pos: Pos2) -> Result<()> {
    node.insert(POS, to_loro(&pos)?)
        .internal_context("could not write a node's position")
}

/// Before an editing spec saved in the old form is written over, sets its
/// default on the input holding it (see [`parse_node`]), unless a value is
/// set there already: written over, the spec no longer holds it.
fn keep_legacy_default(node: &LoroMap, kind: &LoroMap) -> Result<()> {
    let Some(ValueOrContainer::Value(spec)) = kind.get("editing_spec") else {
        return Ok(());
    };
    let mut fields = serde_json::Map::new();
    fields.insert("editing_spec".to_owned(), from_loro(spec)?);
    let Some(default) = migrate_legacy_editing_spec(&mut fields) else {
        return Ok(());
    };
    let Ok(default) = serde_json::from_value::<Value>(default) else {
        return Ok(());
    };
    let values =
        child_map(node, PIN_VALUES).internal_context("a node in the document has no pin values")?;
    if values.get(&own_value_input().0.to_string()).is_none() {
        write_pin_value(&values, own_value_input(), Some(&default))?;
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::super::insert_scene;
    use super::*;
    use crate::document::SceneCall;

    /// A UiNode written before kinds were maps holds its kind as one value:
    /// it still reads, and an edit makes it a map.
    #[test]
    fn a_kind_written_as_one_value_reads_and_becomes_a_map() {
        let doc = LoroDoc::new();
        let scene = SceneId::from_raw(1);
        insert_scene(&doc, scene, "Scene 1", 0.0).unwrap();
        let id: NodeId = "1:0".parse().unwrap();
        let kind = UiNodeKind::Scene(SceneCall::new(SceneId::from_raw(2)));
        let node = scene_child(&doc, scene, NODES)
            .unwrap()
            .insert_container(&id.to_string(), LoroMap::new())
            .unwrap();
        node.insert(NODE_KIND, to_loro(&kind).unwrap()).unwrap();
        write_pos(&node, Pos2::ZERO).unwrap();
        for child in [PIN_VALUES, SPLIT_PINS] {
            node.insert_container(child, LoroMap::new()).unwrap();
        }
        let read = |doc: &LoroDoc| {
            parse_node(node_read(doc, scene, id).unwrap().unwrap())
                .unwrap()
                .kind
        };
        assert_eq!(read(&doc), kind);
        set_kind(&doc, scene, id, &kind).unwrap();
        assert!(child_map(&node, NODE_KIND).is_some());
        assert_eq!(read(&doc), kind);
    }

    /// An Input saved when its default was in its editing spec reads with
    /// that default set on its own input, its range a soft range, and keeps
    /// the default once an edit writes the spec over.
    #[test]
    fn an_input_saved_with_its_default_in_its_editing_spec_still_reads() {
        use serde_json::json;
        use slots::prelude::NumberValue;
        use slots::{EditingSpec, SlotType, TypeKind};
        let doc = LoroDoc::new();
        let scene = SceneId::from_raw(1);
        insert_scene(&doc, scene, "Scene 1", 0.0).unwrap();
        let id: NodeId = "1:0".parse().unwrap();
        let node = scene_child(&doc, scene, NODES)
            .unwrap()
            .insert_container(&id.to_string(), LoroMap::new())
            .unwrap();
        let legacy = json!({
            KIND_VARIANT: "Input",
            "id": "speed",
            "label": "Speed",
            "slot_type": SlotType::single(TypeKind::Number),
            "editing_spec": { "Number": {
                "default": 0.5, "identity": null, "min": 0.0, "max": 2.0, "steps": null
            } },
        });
        let kind = node.insert_container(NODE_KIND, LoroMap::new()).unwrap();
        let serde_json::Value::Object(fields) = legacy else {
            unreachable!()
        };
        for (key, value) in fields {
            kind.insert(&key, to_loro(&value).unwrap()).unwrap();
        }
        write_pos(&node, Pos2::ZERO).unwrap();
        for child in [PIN_VALUES, SPLIT_PINS] {
            node.insert_container(child, LoroMap::new()).unwrap();
        }
        let read = |doc: &LoroDoc| parse_node(node_read(doc, scene, id).unwrap().unwrap()).unwrap();

        let stored = read(&doc);
        let UiNodeKind::Input(input) = &stored.kind else {
            panic!("an Input");
        };
        assert_eq!(input.editing_spec, EditingSpec::ranged(0.0, 2.0));
        let half = Value::Number(NumberValue(0.5));
        assert_eq!(stored.pin_values.get(&own_value_input()), Some(&half));

        set_kind(&doc, scene, id, &stored.kind).unwrap();
        assert_eq!(read(&doc).pin_values.get(&own_value_input()), Some(&half));
    }
}
