use super::{ASSETS, MISSING, child_map, from_loro, write_fields};
use crate::document::{Asset, AssetId};
use loro::{LoroDoc, LoroMap};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt};

pub(in crate::document) fn insert_asset(doc: &LoroDoc, id: AssetId, asset: &Asset) -> Result<()> {
    let map = doc
        .get_map(ASSETS)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add an asset to the document")?;
    write_fields(&map, asset).map(drop)
}

pub(in crate::document) fn update_asset(doc: &LoroDoc, id: AssetId, asset: &Asset) -> Result<()> {
    let map = child_map(&doc.get_map(ASSETS), &id.to_string())
        .with_internal_context(|| format!("asset {id} is not in the document"))?;
    write_fields(&map, asset).map(drop)
}

pub(in crate::document) fn remove_asset(doc: &LoroDoc, id: AssetId) -> Result<()> {
    doc.get_map(ASSETS)
        .delete(&id.to_string())
        .internal_context("could not remove an asset from the document")
}

/// Writes that the person on the machine `machine_id` misses the file of
/// `asset`, or with `None`, that they found it again.
pub(in crate::document) fn set_missing(
    doc: &LoroDoc,
    asset: AssetId,
    machine_id: &str,
    person: Option<&str>,
) -> Result<()> {
    let map = doc.get_map(MISSING);
    let key = format!("{asset}/{machine_id}");
    match person {
        Some(person) => map.insert(&key, person),
        None => map.delete(&key),
    }
    .internal_context("could not write who misses a file")
}

/// Who misses which linked file: the persons, by machine, by asset.
pub(in crate::document) fn missing(
    doc: &LoroDoc,
) -> Result<BTreeMap<AssetId, BTreeMap<String, String>>> {
    let flat: BTreeMap<String, String> = from_loro(doc.get_map(MISSING).get_deep_value())?;
    let mut missing: BTreeMap<AssetId, BTreeMap<String, String>> = BTreeMap::new();
    for (key, person) in flat {
        let (asset, machine_id) = key
            .split_once('/')
            .internal_context("a missing file in the document is not keyed by asset and machine")?;
        missing
            .entry(asset.parse()?)
            .or_default()
            .insert(machine_id.to_owned(), person);
    }
    Ok(missing)
}

/// Every asset the document holds.
pub(in crate::document) fn assets(doc: &LoroDoc) -> Result<BTreeMap<AssetId, Asset>> {
    let assets: BTreeMap<String, Asset> = from_loro(doc.get_map(ASSETS).get_deep_value())?;
    assets
        .into_iter()
        .map(|(id, asset)| Ok((id.parse()?, asset)))
        .collect()
}
