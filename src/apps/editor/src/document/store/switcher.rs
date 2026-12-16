//! A Switcher scene in the document: a map of its columns keyed by id, each a map of its order
//! and its name; the default of what a clip does while hidden; a map of its layers keyed by id,
//! each a map of its name, its order, its values (as a UiNode's slot values) and the placements
//! nested in its inputs (as a UiNode's, [`OWNED`]); and a map of its clips keyed by id, each a
//! UiNode's map without its position or owner, plus its cell - its layer's id and its column's -
//! and what it does while hidden. Two sessions adding a column at once each add their own; two
//! filling one cell: the document keeps both clips, the merge review moves one.

use super::nodes::{StoredAt, node, write_fresh_node_fields, write_values_set_by_owner};
use super::{
    NAME, ORDER, OWNED, SLOT_VALUES, child_of, from_loro, insert_child, parse_keys, remove_child,
    scene, to_loro,
};
use crate::document::{GridCell, NodeId, SceneId, StoredKind};
use coollab_formats::{GridColumn, GridColumnId, LayerId};
use loro::{LoroDoc, LoroMap};
use runtime::operations::prelude::WhileHidden;
use serde::Deserialize;
use std::collections::BTreeMap;
use utils::{Result, ResultExt, sorted_by_order};

/// The kind of a Switcher scene.
pub(super) const SWITCHER: &str = "switcher";
pub(in crate::document) const LAYERS: &str = "layers";
pub(in crate::document) const CLIPS: &str = "clips";
/// Not `columns`, an authored table's map of its columns.
pub(in crate::document) const GRID_COLUMNS: &str = "grid_columns";
pub(super) const WHILE_HIDDEN: &str = "while_hidden";
pub(super) const CELL: &str = "cell";

/// A Switcher scene as the document holds it, its clips and layers unparsed: comparing one with
/// what was projected last tells whether it changed.
#[derive(Clone, PartialEq)]
pub(in crate::document) struct StoredSwitcher {
    /// Where it sits among the authored scenes: they are listed by increasing order.
    pub order: f64,
    pub columns: BTreeMap<GridColumnId, StoredGridColumn>,
    pub while_hidden: WhileHidden,
    pub layers: BTreeMap<LayerId, serde_json::Value>,
    pub clips: BTreeMap<NodeId, serde_json::Value>,
}

/// A Switcher's fields, as its scene's map holds them.
#[derive(Deserialize)]
pub(super) struct SwitcherFields {
    order: f64,
    grid_columns: BTreeMap<String, StoredGridColumn>,
    while_hidden: WhileHidden,
    layers: BTreeMap<String, serde_json::Value>,
    clips: BTreeMap<String, serde_json::Value>,
}

impl SwitcherFields {
    pub fn read(self) -> Result<StoredSwitcher> {
        Ok(StoredSwitcher {
            order: self.order,
            columns: parse_keys(self.grid_columns)?,
            while_hidden: self.while_hidden,
            layers: parse_keys(self.layers)?,
            clips: parse_keys(self.clips)?,
        })
    }
}

impl StoredSwitcher {
    /// One holding nothing.
    pub fn empty() -> Self {
        Self {
            order: 0.0,
            columns: BTreeMap::new(),
            while_hidden: WhileHidden::default(),
            layers: BTreeMap::new(),
            clips: BTreeMap::new(),
        }
    }

    /// Its columns, left to right: by their order, then by their ids.
    pub fn ordered_columns(&self) -> Vec<GridColumn> {
        (sorted_by_order(&self.columns, |(id, column)| (column.order, **id)).into_iter())
            .map(|(id, column)| GridColumn {
                id: *id,
                name: column.name.clone(),
            })
            .collect()
    }
}

/// The Switcher `id` as the document stores it.
pub(in crate::document) fn switcher_read(doc: &LoroDoc, id: SceneId) -> Result<StoredSwitcher> {
    let fields: SwitcherFields = from_loro(scene(doc, id)?.get_deep_value())?;
    fields.read()
}

/// A column of a Switcher as the document holds it: its id is its key.
#[derive(Clone, PartialEq, Deserialize)]
pub(in crate::document) struct StoredGridColumn {
    /// Where it sits: the columns are listed by increasing order, the lowest on the left.
    pub order: f64,
    /// `None` shows its number.
    #[serde(default)]
    pub name: Option<String>,
}

/// A layer as the document holds it.
#[derive(Deserialize)]
pub(in crate::document) struct StoredLayer {
    pub name: String,
    pub order: f64,
    #[serde(rename = "pin_values")]
    pub slot_values: BTreeMap<egui_noodle::InputId, slots::prelude::Value>,
    #[serde(default)]
    pub owned: BTreeMap<slots::SlotId, super::StoredOwned>,
}

/// What a clip holds besides a UiNode's fields.
#[derive(Deserialize)]
pub(in crate::document) struct StoredClipFields {
    pub cell: GridCell,
    #[serde(default)]
    pub while_hidden: Option<WhileHidden>,
}

/// The fields of a new Switcher scene, into its map `scene`: no column, no layer, no clip.
pub(super) fn write_switcher(scene: &LoroMap) -> Result<()> {
    let context = "could not write a Switcher scene";
    scene
        .insert(super::KIND, SWITCHER)
        .internal_context(context)?;
    scene
        .insert(WHILE_HIDDEN, to_loro(&WhileHidden::default())?)
        .internal_context(context)?;
    for child in [GRID_COLUMNS, LAYERS, CLIPS] {
        scene
            .insert_container(child, LoroMap::new())
            .internal_context(context)?;
    }
    Ok(())
}

/// Adds the clip `id`, placing `kind`, in `cell`.
pub(in crate::document) fn insert_clip(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    cell: GridCell,
    kind: &StoredKind,
) -> Result<()> {
    let clip = insert_child(doc, scene, CLIPS, &id.to_string())?;
    write_fresh_node_fields(&clip, kind)?;
    write_values_set_by_owner(&clip, &BTreeMap::new())?;
    clip.insert_container(OWNED, LoroMap::new())
        .internal_context("could not add a clip to the document")?;
    write_cell(&clip, cell)
}

/// Moves the clip stored `at` to `cell`.
pub(in crate::document) fn set_clip_cell(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    cell: GridCell,
) -> Result<()> {
    write_cell(&node(doc, scene, at)?, cell)
}

fn write_cell(clip: &LoroMap, cell: GridCell) -> Result<()> {
    clip.insert(CELL, to_loro(&cell)?)
        .internal_context("could not write the cell of a clip")
}

/// What the clip stored `at` does while hidden: `None` for its Switcher's default.
pub(in crate::document) fn set_clip_while_hidden(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    while_hidden: Option<WhileHidden>,
) -> Result<()> {
    let clip = node(doc, scene, at)?;
    match while_hidden {
        Some(while_hidden) => clip.insert(WHILE_HIDDEN, to_loro(&while_hidden)?),
        None => clip.delete(WHILE_HIDDEN),
    }
    .internal_context("could not write what a clip does while hidden")
}

/// Adds the layer `id`, named `name`, stacked at `order`: nothing set on it, nothing nested in it.
pub(in crate::document) fn insert_layer(
    doc: &LoroDoc,
    scene: SceneId,
    id: LayerId,
    name: &str,
    order: f64,
) -> Result<()> {
    let context = "could not add a layer to the document";
    let layer = insert_child(doc, scene, LAYERS, &id.to_string())?;
    layer.insert(NAME, name).internal_context(context)?;
    layer.insert(ORDER, order).internal_context(context)?;
    for child in [SLOT_VALUES, OWNED] {
        layer
            .insert_container(child, LoroMap::new())
            .internal_context(context)?;
    }
    Ok(())
}

/// Names the layer stored `at`.
pub(in crate::document) fn set_layer_name(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    name: &str,
) -> Result<()> {
    (node(doc, scene, at)?)
        .insert(NAME, name)
        .internal_context("could not rename a layer")
}

/// Stacks the layer stored `at` at `order`.
pub(in crate::document) fn set_layer_order(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    order: f64,
) -> Result<()> {
    (node(doc, scene, at)?)
        .insert(ORDER, order)
        .internal_context("could not move a layer")
}

/// Adds the column `id` to the Switcher `scene`, named `name`, at `order`.
pub(in crate::document) fn insert_grid_column(
    doc: &LoroDoc,
    scene: SceneId,
    id: GridColumnId,
    name: Option<&str>,
    order: f64,
) -> Result<()> {
    let context = "could not add a column to the document";
    let column = insert_child(doc, scene, GRID_COLUMNS, &id.to_string())?;
    column.insert(ORDER, order).internal_context(context)?;
    if let Some(name) = name {
        column.insert(NAME, name).internal_context(context)?;
    }
    Ok(())
}

pub(in crate::document) fn remove_grid_column(
    doc: &LoroDoc,
    scene: SceneId,
    id: GridColumnId,
) -> Result<()> {
    remove_child(doc, scene, GRID_COLUMNS, &id.to_string())
}

/// Names the column `id` of the Switcher `scene`; `None` shows its number.
pub(in crate::document) fn set_grid_column_name(
    doc: &LoroDoc,
    scene: SceneId,
    id: GridColumnId,
    name: Option<&str>,
) -> Result<()> {
    let column = child_of(doc, scene, GRID_COLUMNS, &id.to_string())?;
    match name {
        Some(name) => column.insert(NAME, name),
        None => column.delete(NAME),
    }
    .internal_context("could not rename a column")
}

pub(in crate::document) fn set_grid_column_order(
    doc: &LoroDoc,
    scene: SceneId,
    id: GridColumnId,
    order: f64,
) -> Result<()> {
    (child_of(doc, scene, GRID_COLUMNS, &id.to_string())?)
        .insert(ORDER, order)
        .internal_context("could not move a column")
}

/// What a clip of the Switcher `scene` setting none does while hidden.
pub(in crate::document) fn set_default_while_hidden(
    doc: &LoroDoc,
    scene: SceneId,
    while_hidden: WhileHidden,
) -> Result<()> {
    (self::scene(doc, scene)?)
        .insert(WHILE_HIDDEN, to_loro(&while_hidden)?)
        .internal_context("could not write what a Switcher's clips do while hidden")
}
