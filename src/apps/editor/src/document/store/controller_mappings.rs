use super::{child_map, from_loro, to_loro};
use crate::document::{ControllerMapping, MappingId};
use loro::{LoroDoc, LoroMap};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt};

/// The root map of the mappings, by id, each a map of its fields: a field
/// edited writes only its own key.
pub(in crate::document) const CONTROLLER_MAPPINGS: &str = "controller_mappings";

pub(in crate::document) fn insert_controller_mapping(
    doc: &LoroDoc,
    id: MappingId,
    mapping: &ControllerMapping,
) -> Result<()> {
    let map = doc
        .get_map(CONTROLLER_MAPPINGS)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a controller mapping to the document")?;
    write(&map, mapping)
}

/// Each field of `mapping` that differs from what the mapping `id` holds.
pub(in crate::document) fn set_controller_mapping(
    doc: &LoroDoc,
    id: MappingId,
    mapping: &ControllerMapping,
) -> Result<()> {
    let map = child_map(&doc.get_map(CONTROLLER_MAPPINGS), &id.to_string())
        .with_internal_context(|| format!("controller mapping {id} is not in the document"))?;
    write(&map, mapping)
}

pub(in crate::document) fn remove_controller_mapping(doc: &LoroDoc, id: MappingId) -> Result<()> {
    doc.get_map(CONTROLLER_MAPPINGS)
        .delete(&id.to_string())
        .internal_context("could not remove a controller mapping from the document")
}

pub(in crate::document) fn controller_mappings(
    doc: &LoroDoc,
) -> Result<BTreeMap<MappingId, ControllerMapping>> {
    let stored: BTreeMap<String, ControllerMapping> =
        from_loro(doc.get_map(CONTROLLER_MAPPINGS).get_deep_value())?;
    stored
        .into_iter()
        .map(|(id, mapping)| Ok((id.parse()?, mapping)))
        .collect()
}

fn write(map: &LoroMap, mapping: &ControllerMapping) -> Result<()> {
    let serde_json::Value::Object(fields) = serde_json::to_value(mapping)
        .internal_context("could not serialize a controller mapping")?
    else {
        return Err(utils::internal_error!(
            "a controller mapping does not serialize as a map"
        ));
    };
    for (key, value) in fields {
        let value = to_loro(&value)?;
        if map.get(&key).and_then(|stored| stored.into_value().ok()) != Some(value.clone()) {
            map.insert(&key, value)
                .internal_context("could not write a controller mapping")?;
        }
    }
    Ok(())
}
