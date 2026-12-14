use super::tables::COLUMN_FIELDS;
use super::{
    ASSETS, BAKE_SETTING, BAND_ID, BANDS, CATEGORIES, COLUMNS, CONTENT_HASH, CONVERSION, COPY_FROM,
    ENABLED, FILE, FOLDER, KEYWORDS, METADATA, NAME, NODE_KIND, NODES, ORDER, ORIGIN, POS,
    RESOLUTION_SCALE, REVISION, ROWS, SCENES, SHAPE, SLOT_VALUES, SOURCE, SPLIT_PINS, WIRE_NODE,
    WIRE_OUTPUT, WIRES, child_list, child_map,
};
use loro::{
    Container, Frontiers, LoroDoc, LoroMap, LoroMovableList, LoroValue, PeerID, ValueOrContainer,
};
use std::collections::BTreeSet;
use utils::{Result, ResultExt};

/// After an undo: puts back every field the undo changed although another
/// peer was the last to write it before - an undo reverts my own work, never
/// a teammate's newer one. Loro's undo alone writes my old value over it.
/// See `209-Undo Scope and Drag Preview.md`.
pub(in crate::document) fn keep_others_changes(doc: &LoroDoc, before: &Frontiers) -> Result<()> {
    let old = doc
        .fork_at(before)
        .internal_context("could not read the document as it was before the undo")?;
    let me = doc.peer_id();
    // A scene or a UiNode the undo deleted loses a teammate's changes to it
    // with it: accepted, see `209-Undo Scope and Drag Preview.md`.
    for (old_scene, scene) in common_children(&old.get_map(SCENES), &doc.get_map(SCENES)) {
        for field in [NAME, ORDER, SOURCE, ORIGIN, FOLDER, SHAPE, RESOLUTION_SCALE] {
            keep_other_change(&old_scene, &scene, field, me)?;
        }
        if let (Some(old_nodes), Some(nodes)) =
            (child_map(&old_scene, NODES), child_map(&scene, NODES))
        {
            for (old_node, node) in common_children(&old_nodes, &nodes) {
                for field in [POS, ENABLED, RESOLUTION_SCALE, BAKE_SETTING] {
                    keep_other_change(&old_node, &node, field, me)?;
                }
                // What it is, field by field.
                if let (Some(old_kind), Some(kind)) =
                    (child_map(&old_node, NODE_KIND), child_map(&node, NODE_KIND))
                {
                    keep_other_changes_in(&old_kind, &kind, me)?;
                    // An Audio Levels' bands, band by band. Their order is a list: a
                    // teammate's move or insert the undo reverts is not put back, as a
                    // table's is not.
                    if let (Some(old_bands), Some(bands)) =
                        (child_list(&old_kind, BANDS), child_list(&kind, BANDS))
                    {
                        for (old_band, band) in common_items(&old_bands, &bands, BAND_ID) {
                            keep_other_changes_in(&old_band, &band, me)?;
                        }
                    }
                }
                for child in [SLOT_VALUES, SPLIT_PINS] {
                    if let (Some(old_child), Some(child)) =
                        (child_map(&old_node, child), child_map(&node, child))
                    {
                        keep_other_changes_in(&old_child, &child, me)?;
                    }
                }
            }
        }
        if let (Some(old_wires), Some(wires)) =
            (child_map(&old_scene, WIRES), child_map(&scene, WIRES))
        {
            keep_other_changes_in(&old_wires, &wires, me)?;
        }
        // Keeps a category or a keyword a teammate added or removed; their
        // edits to the description are undone along with mine, as a deleted
        // UiNode's changes are.
        if let (Some(old_metadata), Some(metadata)) =
            (child_map(&old_scene, METADATA), child_map(&scene, METADATA))
        {
            for set in [CATEGORIES, KEYWORDS] {
                if let (Some(old_set), Some(set)) =
                    (child_map(&old_metadata, set), child_map(&metadata, set))
                {
                    keep_other_changes_in(&old_set, &set, me)?;
                }
            }
        }
        // A wire's source and each part of its conversion, field by field.
        if let (Some(old_wires), Some(wires)) =
            (child_map(&old_scene, WIRES), child_map(&scene, WIRES))
        {
            for (old_wire, wire) in common_children(&old_wires, &wires) {
                for field in [WIRE_NODE, WIRE_OUTPUT] {
                    keep_other_change(&old_wire, &wire, field, me)?;
                }
                if let (Some(old_conversion), Some(conversion)) = (
                    child_map(&old_wire, CONVERSION),
                    child_map(&wire, CONVERSION),
                ) {
                    keep_other_changes_in(&old_conversion, &conversion, me)?;
                }
            }
        }
        // A table's orders are lists: a teammate's move or insert the undo
        // reverts is not put back, as a deleted UiNode is not.
        if let (Some(old_columns), Some(columns)) =
            (child_map(&old_scene, COLUMNS), child_map(&scene, COLUMNS))
        {
            for (old_column, column) in common_children(&old_columns, &columns) {
                for field in COLUMN_FIELDS {
                    keep_other_change(&old_column, &column, field, me)?;
                }
            }
        }
        if let (Some(old_rows), Some(rows)) = (child_map(&old_scene, ROWS), child_map(&scene, ROWS))
        {
            for (old_cells, cells) in common_children(&old_rows, &rows) {
                keep_other_changes_in(&old_cells, &cells, me)?;
            }
        }
    }
    for (old_asset, asset) in common_children(&old.get_map(ASSETS), &doc.get_map(ASSETS)) {
        for field in [FILE, COPY_FROM, CONTENT_HASH, REVISION] {
            keep_other_change(&old_asset, &asset, field, me)?;
        }
    }
    Ok(())
}

/// The child maps `old` and `map` both hold under one key, side by side.
fn common_children(old: &LoroMap, map: &LoroMap) -> Vec<(LoroMap, LoroMap)> {
    old.keys()
        .filter_map(|key| Some((child_map(old, &key)?, child_map(map, &key)?)))
        .collect()
}

/// The maps `old` and `list` both hold, side by side, told apart by their value under `key`.
fn common_items(
    old: &LoroMovableList,
    list: &LoroMovableList,
    key: &str,
) -> Vec<(LoroMap, LoroMap)> {
    let maps = |list: &LoroMovableList| -> Vec<(LoroValue, LoroMap)> {
        (0..list.len())
            .filter_map(|index| match list.get(index) {
                Some(ValueOrContainer::Container(Container::Map(map))) => match map.get(key) {
                    Some(ValueOrContainer::Value(id)) => Some((id, map)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };
    let now = maps(list);
    maps(old)
        .into_iter()
        .filter_map(|(id, old_map)| {
            let (_, map) = now.iter().find(|(held, _)| *held == id)?;
            Some((old_map, map.clone()))
        })
        .collect()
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
