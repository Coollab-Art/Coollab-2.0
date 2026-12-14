//! An Audio Levels UiNode's bands, in its `NODE_KIND` map, stored as an authored table's rows are:
//! a map of each band's fields keyed by its id ([`BANDS`]), and a movable list of their ids for
//! their order ([`BAND_ORDER`]).

use super::{BAND_ORDER, BANDS, child_list, child_map_or_inserted, write_fields};
use coollab_formats::{AudioBand, BandId};
use loro::{LoroMap, LoroMovableList, LoroValue, ValueOrContainer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utils::{FloatBits, ListEdit, Result, ResultExt, internal_error, list_edits};

/// A band as its map holds it: its id is its key.
#[derive(Serialize, Deserialize)]
struct BandFields {
    name: String,
    center_in_hertz: FloatBits<f64>,
    width_in_octaves: FloatBits<f64>,
}

/// `bands` into `kind`, the map of an Audio Levels' kind, by the fewest steps: a band added
/// inserted, one removed deleted, one moved moved - never the others along -, and in each band
/// only the fields that changed written. So two peers renaming a band and moving another both
/// keep theirs.
pub(super) fn write_bands(kind: &LoroMap, bands: &[AudioBand]) -> Result<()> {
    let context = "could not write the bands of an Audio Levels node";
    let maps = child_map_or_inserted(kind, BANDS)?;
    let order = match child_list(kind, BAND_ORDER) {
        Some(order) => order,
        None => kind
            .insert_container(BAND_ORDER, LoroMovableList::new())
            .internal_context(context)?,
    };
    let stored = distinct_order(&order)?;
    let wanted: Vec<String> = bands.iter().map(|band| band.id.to_string()).collect();
    for edit in list_edits(&stored, &wanted) {
        match edit {
            ListEdit::Remove { at } => order.delete(at, 1),
            ListEdit::Move { from, to } => order.mov(from, to),
            ListEdit::Insert { at, item } => order.insert(at, item),
        }
        .internal_context(context)?;
    }
    let gone: Vec<String> = (maps.keys())
        .map(|key| key.to_string())
        .filter(|key| !wanted.contains(key))
        .collect();
    for key in gone {
        maps.delete(&key).internal_context(context)?;
    }
    for (band, key) in bands.iter().zip(&wanted) {
        let fields = BandFields {
            name: band.name.clone(),
            center_in_hertz: band.center_in_hertz,
            width_in_octaves: band.width_in_octaves,
        };
        write_fields(&child_map_or_inserted(&maps, key)?, &fields)?;
    }
    Ok(())
}

/// The ids `order` lists, each once: a repeat - two peers' undos each putting a removed band back
/// - deleted from it.
fn distinct_order(order: &LoroMovableList) -> Result<Vec<String>> {
    let mut distinct = Vec::new();
    let mut repeats = Vec::new();
    for index in 0..order.len() {
        let Some(ValueOrContainer::Value(LoroValue::String(id))) = order.get(index) else {
            return Err(internal_error!(
                "an Audio Levels node's band order in the document lists no id at {index}"
            ));
        };
        let id = id.to_string();
        if distinct.contains(&id) {
            repeats.push(index);
        } else {
            distinct.push(id);
        }
    }
    for index in repeats.into_iter().rev() {
        order
            .delete(index, 1)
            .internal_context("could not reorder the bands of an Audio Levels node")?;
    }
    Ok(distinct)
}

/// The bands [`write_bands`] wrote, from their map and their order as JSON, in their order: each
/// once, however many times two peers' undos listed it. One the order does not list - which no
/// edit leaves - still shows, last, rather than being lost.
pub(super) fn read_bands(
    maps: serde_json::Value,
    order: serde_json::Value,
) -> Result<Vec<AudioBand>> {
    let context = "the bands of an Audio Levels node in the document are malformed";
    let mut maps: BTreeMap<String, BandFields> =
        serde_json::from_value(maps).internal_context(context)?;
    let order: Vec<String> = serde_json::from_value(order).internal_context(context)?;
    let mut ordered: Vec<(String, BandFields)> = (order.into_iter())
        .filter_map(|key| Some((key.clone(), maps.remove(&key)?)))
        .collect();
    ordered.extend(maps);
    (ordered.into_iter())
        .map(|(key, fields)| {
            Ok(AudioBand {
                id: key.parse::<BandId>()?,
                name: fields.name,
                center_in_hertz: fields.center_in_hertz,
                width_in_octaves: fields.width_in_octaves,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use coollab_formats::AudioBands;
    use loro::LoroDoc;

    fn ids(bands: &[AudioBand]) -> Vec<BandId> {
        bands.iter().map(|band| band.id).collect()
    }

    /// Two peers' undos each putting a removed band back list it twice: it reads once, and the
    /// next write lists it once.
    #[test]
    fn a_band_listed_twice_is_one_band() {
        let doc = LoroDoc::new();
        let kind = doc.get_map("kind");
        let bands = AudioBands::default();
        let bands = bands.bands();
        write_bands(&kind, bands).unwrap();
        let order = child_list(&kind, BAND_ORDER).unwrap();
        order.insert(4, bands[1].id.to_string()).unwrap();

        let read = |kind: &LoroMap| {
            let stored = serde_json::to_value(kind.get_deep_value()).unwrap();
            read_bands(stored[BANDS].clone(), stored[BAND_ORDER].clone()).unwrap()
        };
        assert_eq!(ids(&read(&kind)), ids(bands));
        write_bands(&kind, bands).unwrap();
        assert_eq!(order.len(), bands.len());
        assert_eq!(ids(&read(&kind)), ids(bands));
    }
}
