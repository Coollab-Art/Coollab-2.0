//! A Switcher scene as the editor shows it: its layers, each with its values and the placements
//! nested in its inputs, and its clips, each a placement in a cell of its grid. Projected whole
//! from the document at each change of it, and translated to what `coollab-formats` compiles
//! (`coollab_formats::Switcher`).

use super::derived::refresh_placement;
use super::projection::{
    authored, bind_placement, nested_of, nested_tree, resolve_outputs, take_nested,
};
use super::store::{StoredClipFields, StoredLayer, StoredSwitcher};
use super::translation::{compiled_nested, compiled_placement};
use super::{
    AuthoredSceneSpec, Changes, Derived, Document, InputValues, NestedAt, NestedPath,
    NestedPlacement, NodeId, Placement, PlacementAt, PlacementView, SceneId, UiNodeKind, store,
};
use coollab_formats::{
    Clip, GridColumnId, Layer, LayerId, Switcher, SwitcherSettings, layer_inputs,
};
use egui_noodle::InputId;
use runtime::operations::prelude::WhileHidden;
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
use slots::{Interface, SlotId};
use std::collections::{BTreeMap, BTreeSet};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// A cell of a Switcher's grid: a layer, and a column of it, each by its id, so moving or adding
/// a column or a layer moves no clip.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
pub struct GridCell {
    pub layer: LayerId,
    pub column: GridColumnId,
}

/// A Switcher scene as the editor shows it.
pub struct SwitcherSource {
    /// Where it sits among the authored scenes: listed by increasing order.
    pub(super) order: f64,
    pub(super) settings: SwitcherSettings,
    pub(super) layers: BTreeMap<LayerId, ProjectedLayer>,
    pub(super) clips: BTreeMap<NodeId, ProjectedClip>,
    /// Where each placement nested in an input of a clip or a layer is, at any depth, by its id
    /// (`GraphSource::nested`): its path starts at the clip's id, or the layer's
    /// ([`layer_node_id`]).
    pub(super) nested: BTreeMap<NodeId, NestedAt>,
    /// As the document stored it when projected: what tells a clip or a layer that changed.
    stored: StoredSwitcher,
}

/// A layer of a Switcher, as the editor shows it.
pub struct ProjectedLayer {
    pub name: String,
    /// Where it stacks: the lowest at the bottom.
    pub order: f64,
    /// What the user set on its values (`coollab_formats::layer_inputs`), as a UiNode's slot
    /// values.
    pub(super) slot_values: BTreeMap<InputId, Value>,
    /// Its transition and its blend, each under the input it feeds.
    pub nested: BTreeMap<SlotId, NestedPlacement>,
    /// Its values' slots, read from its Switcher's columns.
    pub(super) derived: Derived,
}

/// A clip of a Switcher, as the editor shows it.
pub struct ProjectedClip {
    pub cell: GridCell,
    pub placement: Placement,
    /// `None` for its Switcher's default.
    pub while_hidden: Option<WhileHidden>,
}

/// The id a layer is keyed by among UiNodes and placements: the value store keys its values by it.
pub fn layer_node_id(layer: LayerId) -> NodeId {
    NodeId::from_authored(layer.as_authored())
}

impl SwitcherSource {
    pub fn settings(&self) -> &SwitcherSettings {
        &self.settings
    }

    /// Whether `cell` is one of its cells: its layer and its column are there.
    pub fn has_cell(&self, cell: GridCell) -> bool {
        self.layers.contains_key(&cell.layer) && self.settings.column_index(cell.column).is_some()
    }

    /// The order of a column added on the right of the others.
    pub fn order_after_last_column(&self) -> f64 {
        (self.stored.columns.values())
            .map(|column| column.order + 1.0)
            .fold(0.0, f64::max)
    }

    /// Its columns, left to right, each with its order.
    pub fn column_orders(&self) -> Vec<(GridColumnId, f64)> {
        (self.settings.columns.iter())
            .filter_map(|column| Some((column.id, self.stored.columns.get(&column.id)?.order)))
            .collect()
    }

    pub fn layers(&self) -> &BTreeMap<LayerId, ProjectedLayer> {
        &self.layers
    }

    /// Its layers, bottom first: by their order, then their ids, as they stack.
    pub fn stacked_layers(&self) -> Vec<(LayerId, &ProjectedLayer)> {
        let mut layers: Vec<_> = self.layers.iter().map(|(id, layer)| (*id, layer)).collect();
        layers.sort_by(|(a_id, a), (b_id, b)| a.order.total_cmp(&b.order).then(a_id.cmp(b_id)));
        layers
    }

    pub fn clips(&self) -> &BTreeMap<NodeId, ProjectedClip> {
        &self.clips
    }

    /// The clips in `cell`, by id: more than one only after a merge of two sessions.
    pub fn clips_in(&self, cell: GridCell) -> impl Iterator<Item = NodeId> + '_ {
        (self.clips.iter())
            .filter(move |(_, clip)| clip.cell == cell)
            .map(|(id, _)| *id)
    }

    /// The layer keyed by `id` among UiNodes ([`layer_node_id`]).
    pub fn layer_of_node(&self, id: NodeId) -> Option<(LayerId, &ProjectedLayer)> {
        let layer = LayerId::from_authored(id.as_authored());
        Some((layer, self.layers.get(&layer)?))
    }

    /// Every id it holds: its clips', its layers', and those of the placements nested in them.
    pub fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        (self.clips.keys().copied())
            .chain(self.layers.keys().map(|layer| layer_node_id(*layer)))
            .chain(self.nested.keys().copied())
    }

    /// Every placement it holds - its clips, and those nested in a clip or a layer - by id.
    pub fn placements(&self) -> impl Iterator<Item = (NodeId, &Placement)> {
        let of_clips = (self.clips.values()).flat_map(|clip| clip.placement.placements());
        let of_layers = (self.layers.values())
            .flat_map(|layer| layer.nested.values())
            .flat_map(|nested| nested.placement.placements());
        (of_clips.chain(of_layers)).map(|placement| (NodeId::placing(placement.id), placement))
    }

    /// The placement `id` - a clip, or one nested in a clip or a layer - and where it is.
    pub fn placement_view(&self, scene: SceneId, id: NodeId) -> Option<PlacementView<'_>> {
        if let Some(clip) = self.clips.get(&id) {
            return Some(PlacementView {
                placement: &clip.placement,
                at: PlacementAt::InCell {
                    scene,
                    cell: clip.cell,
                },
            });
        }
        let at = self.nested.get(&id)?;
        Some(PlacementView {
            placement: self.nested_placement(&at.path)?,
            at: PlacementAt::Nested {
                owner: at.holder,
                input: at.input.clone(),
            },
        })
    }

    /// The placement nested at `path`, from a clip or a layer.
    fn nested_placement(&self, path: &NestedPath) -> Option<&Placement> {
        let (first, deeper) = path.inputs.split_first()?;
        let mut placement = &self.nested_in_inputs_of(path.node)?.get(first)?.placement;
        for input in deeper {
            placement = &placement.nested.get(input)?.placement;
        }
        Some(placement)
    }

    /// The placements nested in `holder` - a clip, a layer or a placement nested in either - at
    /// any depth.
    pub(super) fn nested_under(&self, holder: NodeId) -> Vec<NodeId> {
        (self.nested.keys().copied())
            .filter(|nested| {
                let mut held_by = self.nested.get(nested).map(|at| at.holder);
                while let Some(holding) = held_by {
                    if holding == holder {
                        return true;
                    }
                    held_by = self.nested.get(&holding).map(|at| at.holder);
                }
                false
            })
            .collect()
    }

    /// Where the placement `id` nested in an input is.
    pub fn nested_at(&self, id: NodeId) -> Option<&NestedAt> {
        self.nested.get(&id)
    }

    /// The placements nested in the inputs of `holder` - a clip, a layer, or a placement nested
    /// in either - by input.
    pub fn nested_in_inputs_of(
        &self,
        holder: NodeId,
    ) -> Option<&BTreeMap<SlotId, NestedPlacement>> {
        if let Some(clip) = self.clips.get(&holder) {
            return Some(&clip.placement.nested);
        }
        if let Some((_, layer)) = self.layer_of_node(holder) {
            return Some(&layer.nested);
        }
        let at = self.nested.get(&holder)?;
        Some(&self.nested_placement(&at.path)?.nested)
    }
}

impl ProjectedLayer {
    /// What it sets on its values, read through its slots.
    pub fn input_values(&self) -> InputValues<'_> {
        InputValues::of_intrinsic(&self.slot_values, &self.derived)
    }

    pub fn derived(&self) -> &Derived {
        &self.derived
    }
}

impl Document {
    /// The Switcher of the scene `scene`; `None` for any other.
    pub fn switcher(&self, scene: SceneId) -> Option<&SwitcherSource> {
        self.scene(scene)?.switcher_source()
    }

    /// The Switcher holding the clip, the layer or the placement nested in one `id`.
    pub(super) fn switcher_source_of(&self, id: NodeId) -> Option<&SwitcherSource> {
        self.switcher(self.scene_of(id)?)
    }

    /// The Switcher scene `scene`, in the form `coollab-formats` compiles: each placement
    /// setting only the values of its compile-time inputs, one whose pins are not known yet
    /// nested in nothing.
    pub fn to_switcher(&self, scene: SceneId) -> Result<Switcher> {
        let source = (self.switcher(scene))
            .with_internal_context(|| format!("compiling scene {scene}, which is no Switcher"))?;
        let layers = (source.layers.iter())
            .map(|(id, layer)| Layer {
                id: *id,
                name: layer.name.clone(),
                order: layer.order,
                nested: compiled_nested(&layer.nested),
            })
            .collect();
        let clips = (source.clips.values())
            .map(|clip| Clip {
                cell: (clip.cell.layer, clip.cell.column),
                placement: compiled_placement(&clip.placement),
                while_hidden: clip.while_hidden,
            })
            .collect();
        Ok(Switcher {
            scene,
            settings: source.settings.clone(),
            layers,
            clips,
        })
    }

    /// The Switcher scene `id` projected from `stored`, whole: each placement derived again from
    /// the entries. Notes in `changes` what changed, and forgets what is gone.
    pub(super) fn project_switcher(
        &mut self,
        id: SceneId,
        stored: StoredSwitcher,
        changes: &mut Changes,
    ) -> Result<SwitcherSource> {
        let previous = self
            .scenes
            .get(&id)
            .and_then(|scene| scene.switcher_source());
        let (changed, gone) = match previous {
            Some(previous) if previous.stored == stored => (BTreeSet::new(), Vec::new()),
            Some(previous) => {
                if previous.order != stored.order {
                    changes.scenes.insert(id);
                }
                changes.note_wires(id);
                let changed = changed_holders(&previous.stored, &stored);
                let held_by_changed = |node: &NodeId| {
                    changed.contains(node)
                        || (previous.nested.get(node))
                            .is_some_and(|at| changed.contains(&at.path.node))
                };
                let gone: Vec<NodeId> = previous.ids().filter(held_by_changed).collect();
                (changed, gone)
            }
            None => {
                changes.scenes.insert(id);
                let changed = (stored.clips.keys().copied())
                    .chain(stored.layers.keys().map(|layer| layer_node_id(*layer)))
                    .collect();
                (changed, Vec::new())
            }
        };
        for node in gone {
            self.forget_node(node, id);
            changes.note_node(id, node);
        }
        let mut switcher = build_switcher(&stored, |placement| {
            refresh_placement(placement, &self.entries, AuthoredSceneSpec::Switcher);
        })?;
        switcher.stored = stored;
        for node in switcher.ids().collect::<Vec<_>>() {
            self.scene_of.insert(node, id);
        }
        // What a clip or a layer that changed holds is new: its interfaces read, its tables
        // changed.
        let fresh: Vec<(NodeId, BTreeSet<slots::SlotPath>)> = (switcher.placements())
            .filter(|(node, _)| {
                changed.contains(node)
                    || (switcher.nested.get(node)).is_some_and(|at| changed.contains(&at.path.node))
            })
            .map(|(node, placement)| {
                (
                    node,
                    placement.values.values.tables.keys().cloned().collect(),
                )
            })
            .collect();
        for (node, tables) in fresh {
            self.interfaces_read.insert(node);
            changes.note_node(id, node);
            self.note_node_tables(node, tables);
        }
        Ok(switcher)
    }

    /// The placements of the Switcher `scene` placing one of `placing`, their pins read anew from
    /// the entries, those nested in each with it. Returns whether it held one.
    pub(super) fn refresh_switcher_placements(
        &mut self,
        scene: SceneId,
        placing: &BTreeSet<SceneId>,
    ) -> bool {
        let entries = &self.entries;
        let Some(switcher) =
            (self.scenes.get_mut(&scene)).and_then(|scene| scene.source.switcher_source_mut())
        else {
            return false;
        };
        let shapes = |placement: &Placement| {
            (placement.placements().iter()).any(|placement| {
                placement
                    .placed
                    .scene()
                    .is_some_and(|scene| placing.contains(&scene))
            })
        };
        let mut refreshed = Vec::new();
        let SwitcherSource {
            clips,
            layers,
            nested,
            ..
        } = switcher;
        let roots = (clips.values_mut().map(|clip| &mut clip.placement)).chain(
            (layers.values_mut())
                .flat_map(|layer| layer.nested.values_mut())
                .map(|nested| &mut nested.placement),
        );
        for placement in roots {
            if !shapes(placement) {
                continue;
            }
            refresh_placement(placement, entries, AuthoredSceneSpec::Switcher);
            resolve_outputs(&mut placement.nested, nested);
            bind_placement(placement);
            refreshed.extend(
                placement
                    .placements()
                    .iter()
                    .map(|placement| NodeId::placing(placement.id)),
            );
        }
        let any = !refreshed.is_empty();
        self.interfaces_read.extend(refreshed);
        any
    }
}

/// The clips and the layers - by the id their placements are keyed by - that `now` adds, changes
/// or removes from `before`.
fn changed_holders(before: &StoredSwitcher, now: &StoredSwitcher) -> BTreeSet<NodeId> {
    let clips = (before.clips.keys().chain(now.clips.keys()))
        .filter(|clip| before.clips.get(clip) != now.clips.get(clip))
        .copied();
    // A layer's values' slots follow the columns.
    let columns_changed = before.columns != now.columns;
    let layers = (before.layers.keys().chain(now.layers.keys()))
        .filter(|layer| columns_changed || before.layers.get(layer) != now.layers.get(layer))
        .map(|layer| layer_node_id(*layer));
    clips.chain(layers).collect()
}

/// The Switcher `stored` holds, each placement refreshed by `refresh` before what is nested in it
/// is resolved and bound.
fn build_switcher(
    stored: &StoredSwitcher,
    mut refresh: impl FnMut(&mut Placement),
) -> Result<SwitcherSource> {
    let mut at = Vec::new();
    let settings = SwitcherSettings {
        columns: stored.ordered_columns(),
        while_hidden: stored.while_hidden,
    };
    let layer_interface = || -> Result<Interface> {
        Ok(Interface {
            inputs: layer_inputs(&settings.columns)?,
            outputs: Vec::new(),
        })
    };
    let mut layers = BTreeMap::new();
    for (layer_id, raw) in &stored.layers {
        let StoredLayer {
            name,
            order,
            slot_values,
            owned,
        } = serde_json::from_value(raw.clone())
            .internal_context("a layer in the document is malformed")?;
        let node = layer_node_id(*layer_id);
        let path = NestedPath {
            node,
            inputs: Vec::new(),
        };
        let mut nested = nested_tree(nested_of(owned)?, node, &path, &mut at)?;
        for nested in nested.values_mut() {
            refresh(&mut nested.placement);
        }
        let layer = ProjectedLayer {
            name,
            order,
            slot_values,
            nested,
            derived: Derived::of_own(layer_interface()),
        };
        layers.insert(*layer_id, layer);
    }
    let mut clips = BTreeMap::new();
    for (clip_id, raw) in &stored.clips {
        let StoredClipFields { cell, while_hidden } = serde_json::from_value(raw.clone())
            .internal_context("a clip in the document is malformed")?;
        let mut node = store::parse_node(raw.clone())?;
        let nested = take_nested(&mut node)?;
        let (authored, _) = authored(node)?;
        let UiNodeKind::Placement(mut placement) =
            authored.into_ui_node(*clip_id, String::new()).kind
        else {
            return Err(internal_error!("clip {clip_id} places no scene"));
        };
        let path = NestedPath {
            node: *clip_id,
            inputs: Vec::new(),
        };
        placement.nested = nested_tree(nested, *clip_id, &path, &mut at)?;
        refresh(&mut placement);
        clips.insert(
            *clip_id,
            ProjectedClip {
                cell,
                placement,
                while_hidden,
            },
        );
    }
    let nested: BTreeMap<NodeId, NestedAt> = at.into_iter().collect();
    for layer in layers.values_mut() {
        resolve_outputs(&mut layer.nested, &nested);
        for held in layer.nested.values_mut() {
            bind_placement(&mut held.placement);
        }
    }
    for clip in clips.values_mut() {
        resolve_outputs(&mut clip.placement.nested, &nested);
        bind_placement(&mut clip.placement);
    }
    Ok(SwitcherSource {
        order: stored.order,
        settings,
        layers,
        clips,
        nested,
        stored: stored.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::super::{AuthoredIdMinter, Edit, input_id, new_scene_id};
    use super::*;
    use coollab_formats::{SELECTION_INPUT, selection_options};
    use scene_format::EntryMetadata;
    use slots::SlotPath;
    use slots::prelude::EnumValue;

    /// A Switcher of three columns, left to right, and one layer.
    fn switcher(
        document: &mut Document,
        minter: &mut AuthoredIdMinter,
    ) -> (SceneId, LayerId, [GridColumnId; 3]) {
        let scene = new_scene_id().unwrap();
        let layer: LayerId = minter.mint();
        let columns: [GridColumnId; 3] = std::array::from_fn(|_| minter.mint());
        Edit::AddScene {
            id: scene,
            name: "Switcher".to_owned(),
            spec: AuthoredSceneSpec::Switcher,
            metadata: EntryMetadata::default(),
        }
        .apply(document)
        .unwrap();
        for (order, id) in (0..).zip(columns) {
            Edit::AddGridColumn {
                scene,
                id,
                name: None,
                order: f64::from(order),
            }
            .apply(document)
            .unwrap();
        }
        Edit::AddLayer {
            scene,
            id: layer,
            name: "Layer 1".to_owned(),
            order: 0.0,
        }
        .apply(document)
        .unwrap();
        (scene, layer, columns)
    }

    fn add_clip(
        document: &mut Document,
        minter: &mut AuthoredIdMinter,
        scene: SceneId,
        cell: GridCell,
    ) -> NodeId {
        let id = minter.mint();
        let kind = scene_kind(document, "generator.fs");
        Edit::AddClip {
            id,
            scene,
            cell,
            kind,
        }
        .apply(document)
        .unwrap();
        id
    }

    #[test]
    fn a_clip_is_found_in_its_cell_with_its_pins() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let (scene, layer, columns) = switcher(&mut document, &mut minter);
        let cell = GridCell {
            layer,
            column: columns[1],
        };
        let clip = add_clip(&mut document, &mut minter, scene, cell);

        let view = document.placement(clip).unwrap();
        assert_eq!(view.at, PlacementAt::InCell { scene, cell });
        assert!(view.derived().interface().is_some());
        let switcher = document.to_switcher(scene).unwrap();
        assert_eq!(switcher.clips.len(), 1);
        assert_eq!(switcher.clips[0].cell, (layer, columns[1]));
    }

    #[test]
    fn a_clip_moves_and_goes_and_a_layer_takes_its_clips_with_it() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let (scene, layer, columns) = switcher(&mut document, &mut minter);
        let cell = |column| GridCell { layer, column };
        let first = add_clip(&mut document, &mut minter, scene, cell(columns[0]));
        let second = add_clip(&mut document, &mut minter, scene, cell(columns[1]));

        let to = cell(columns[2]);
        Edit::MoveClip { id: first, to }
            .apply(&mut document)
            .unwrap();
        assert_eq!(document.switcher(scene).unwrap().clips()[&first].cell, to);
        // The column of a clip stays.
        let remove = Edit::RemoveGridColumn {
            scene,
            id: columns[2],
        };
        assert!(remove.apply(&mut document).is_err());

        Edit::RemoveClip(first).apply(&mut document).unwrap();
        assert!(document.placement(first).is_none());
        Edit::RemoveLayer(layer).apply(&mut document).unwrap();
        assert!(document.placement(second).is_none());
        assert!(document.switcher(scene).unwrap().clips().is_empty());
    }

    /// A column set on a layer's selection is what the value store reads under the layer's id.
    #[test]
    fn a_layer_selection_set_on_its_values_is_what_the_value_store_reads() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let (scene, layer, _) = switcher(&mut document, &mut minter);
        let columns = document.switcher(scene).unwrap().settings().columns.clone();
        let second_column = Value::Enum(EnumValue::from_option(&selection_options(&columns)[2]));
        let node = layer_node_id(layer);
        Edit::SetSlotValue {
            id: node,
            input: input_id(SELECTION_INPUT),
            value: Some(second_column.clone()),
        }
        .apply(&mut document)
        .unwrap();

        let selection = SlotPath::of_slot(SlotId::new(SELECTION_INPUT).unwrap());
        let (read, misfit) = (document.input_values(node).unwrap())
            .unwired_value(&selection)
            .unwrap();
        assert!(misfit.is_none());
        assert_eq!(read.into_owned(), second_column);
        assert_eq!(document.scene_of(node), Some(scene));
    }
}
