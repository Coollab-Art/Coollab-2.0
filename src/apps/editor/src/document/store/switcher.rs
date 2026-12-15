//! A Switcher scene in the document: a movable list of its columns, each a map of its name; the
//! default of what a clip does while hidden; a map of its layers keyed by id, each a map of its
//! name, its order, its values (as a UiNode's slot values) and the placements nested in its
//! inputs (as a UiNode's, [`OWNED`]); and a map of its clips keyed by id, each a UiNode's map
//! without its position or owner, plus its cell and what it does while hidden. Two sessions may
//! fill one cell: the document keeps both clips, the merge review moves one.

use super::nodes::{write_fresh_node_fields, write_owner};
use super::{NAME, ORDER, OWNED, SLOT_VALUES, child_list, child_map, scene, scene_child, to_loro};
use crate::document::{GridCell, NodeId, SceneId, StoredKind};
use coollab_formats::{Column, LayerId, SwitcherSettings};
use loro::{LoroDoc, LoroMap, LoroMovableList};
use runtime::operations::prelude::WhileHidden;
use serde::Deserialize;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt};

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
    pub settings: SwitcherSettings,
    pub layers: BTreeMap<LayerId, serde_json::Value>,
    pub clips: BTreeMap<NodeId, serde_json::Value>,
}

/// A Switcher's fields, as its scene's map holds them.
#[derive(Deserialize)]
pub(super) struct SwitcherFields {
    order: f64,
    grid_columns: Vec<Column>,
    while_hidden: WhileHidden,
    layers: BTreeMap<String, serde_json::Value>,
    clips: BTreeMap<String, serde_json::Value>,
}

impl SwitcherFields {
    pub fn read(self) -> Result<StoredSwitcher> {
        let layers = (self.layers.into_iter())
            .map(|(id, layer)| Ok((id.parse()?, layer)))
            .collect::<Result<_>>()?;
        let clips = (self.clips.into_iter())
            .map(|(id, clip)| Ok((id.parse()?, clip)))
            .collect::<Result<_>>()?;
        Ok(StoredSwitcher {
            order: self.order,
            settings: SwitcherSettings {
                columns: self.grid_columns,
                while_hidden: self.while_hidden,
            },
            layers,
            clips,
        })
    }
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
    scene
        .insert_container(GRID_COLUMNS, LoroMovableList::new())
        .internal_context(context)?;
    for child in [LAYERS, CLIPS] {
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
    let clip = scene_child(doc, scene, CLIPS)?
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a clip to the document")?;
    write_fresh_node_fields(&clip, kind)?;
    write_owner(&clip, None, &BTreeMap::new())?;
    clip.insert_container(OWNED, LoroMap::new())
        .internal_context("could not add a clip to the document")?;
    write_cell(&clip, cell)
}

/// Moves the clip `id` to `cell`.
pub(in crate::document) fn set_clip_cell(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    cell: GridCell,
) -> Result<()> {
    write_cell(&clip(doc, scene, id)?, cell)
}

fn write_cell(clip: &LoroMap, cell: GridCell) -> Result<()> {
    clip.insert(CELL, to_loro(&cell)?)
        .internal_context("could not write the cell of a clip")
}

/// What the clip `id` does while hidden: `None` for its Switcher's default.
pub(in crate::document) fn set_clip_while_hidden(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    while_hidden: Option<WhileHidden>,
) -> Result<()> {
    let clip = clip(doc, scene, id)?;
    match while_hidden {
        Some(while_hidden) => clip.insert(WHILE_HIDDEN, to_loro(&while_hidden)?),
        None => clip.delete(WHILE_HIDDEN),
    }
    .internal_context("could not write what a clip does while hidden")
}

pub(in crate::document) fn remove_clip(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<()> {
    scene_child(doc, scene, CLIPS)?
        .delete(&id.to_string())
        .internal_context("could not remove a clip from the document")
}

fn clip(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<LoroMap> {
    child_map(&scene_child(doc, scene, CLIPS)?, &id.to_string())
        .with_internal_context(|| format!("clip {id} is not in scene {scene}"))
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
    let layer = scene_child(doc, scene, LAYERS)?
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context(context)?;
    layer.insert(NAME, name).internal_context(context)?;
    layer.insert(ORDER, order).internal_context(context)?;
    for child in [SLOT_VALUES, OWNED] {
        layer
            .insert_container(child, LoroMap::new())
            .internal_context(context)?;
    }
    Ok(())
}

pub(in crate::document) fn remove_layer(doc: &LoroDoc, scene: SceneId, id: LayerId) -> Result<()> {
    scene_child(doc, scene, LAYERS)?
        .delete(&id.to_string())
        .internal_context("could not remove a layer from the document")
}

pub(in crate::document) fn set_layer_name(
    doc: &LoroDoc,
    scene: SceneId,
    id: LayerId,
    name: &str,
) -> Result<()> {
    (layer(doc, scene, id)?)
        .insert(NAME, name)
        .internal_context("could not rename a layer")
}

pub(in crate::document) fn set_layer_order(
    doc: &LoroDoc,
    scene: SceneId,
    id: LayerId,
    order: f64,
) -> Result<()> {
    (layer(doc, scene, id)?)
        .insert(ORDER, order)
        .internal_context("could not move a layer")
}

fn layer(doc: &LoroDoc, scene: SceneId, id: LayerId) -> Result<LoroMap> {
    child_map(&scene_child(doc, scene, LAYERS)?, &id.to_string())
        .with_internal_context(|| format!("layer {id} is not in scene {scene}"))
}

/// Makes the Switcher `scene` `count` columns wide: new ones, unnamed, on the right, or the
/// rightmost removed.
pub(in crate::document) fn set_column_count(
    doc: &LoroDoc,
    scene: SceneId,
    count: usize,
) -> Result<()> {
    let columns = grid_columns(doc, scene)?;
    let context = "could not change the columns of a Switcher";
    while columns.len() < count {
        columns
            .push_container(LoroMap::new())
            .internal_context(context)?;
    }
    if columns.len() > count {
        columns
            .delete(count, columns.len() - count)
            .internal_context(context)?;
    }
    Ok(())
}

/// Names the column `column` of the Switcher `scene`; `None` shows its number.
pub(in crate::document) fn set_column_name(
    doc: &LoroDoc,
    scene: SceneId,
    column: usize,
    name: Option<&str>,
) -> Result<()> {
    let columns = grid_columns(doc, scene)?;
    let Some(loro::ValueOrContainer::Container(loro::Container::Map(map))) = columns.get(column)
    else {
        return Err(utils::internal_error!(
            "the Switcher {scene} has no column {column}"
        ));
    };
    match name {
        Some(name) => map.insert(NAME, name),
        None => map.delete(NAME),
    }
    .internal_context("could not rename a column")
}

fn grid_columns(doc: &LoroDoc, scene: SceneId) -> Result<LoroMovableList> {
    child_list(&self::scene(doc, scene)?, GRID_COLUMNS)
        .with_internal_context(|| format!("scene {scene} in the document is not a Switcher"))
}

/// What a clip of the Switcher `scene` setting none does while hidden.
pub(in crate::document) fn set_while_hidden(
    doc: &LoroDoc,
    scene: SceneId,
    while_hidden: WhileHidden,
) -> Result<()> {
    (self::scene(doc, scene)?)
        .insert(WHILE_HIDDEN, to_loro(&while_hidden)?)
        .internal_context("could not write what a Switcher's clips do while hidden")
}
