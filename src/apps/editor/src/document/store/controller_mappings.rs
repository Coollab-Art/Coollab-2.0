use super::{child_map, from_loro, write_fields};
use crate::document::{ControllerMapping, MappingId};
use loro::{LoroDoc, LoroMap};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt};

/// The root map of the mappings, by id, each a map of its fields: a field
/// edited writes only its own key. Its `action` is one field, written whole: two
/// peers editing a mapping's range and its takeover at once keep one of the two.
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
    write_fields(&map, mapping).map(drop)
}

/// Each field of `mapping` that differs from what the mapping `id` holds.
pub(in crate::document) fn set_controller_mapping(
    doc: &LoroDoc,
    id: MappingId,
    mapping: &ControllerMapping,
) -> Result<()> {
    let map = child_map(&doc.get_map(CONTROLLER_MAPPINGS), &id.to_string())
        .with_internal_context(|| format!("controller mapping {id} is not in the document"))?;
    write_fields(&map, mapping).map(drop)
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
