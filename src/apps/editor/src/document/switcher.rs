//! A Switcher scene as the editor shows it: its layers, each with its values and the placements
//! nested in its inputs, and its clips, each a placement in a cell of its grid. Projected from the
//! document a clip or a layer at a time, and translated to what `coollab-formats` compiles
//! (`coollab_formats::Switcher`).

use super::derived::refresh_placement;
use super::projection::{
    NodeChange, bind_placement, carry_nested_derived, carry_or_refresh, changed_tables, nested_of,
    nested_tree, placement_with_nested, resolve_outputs,
};
use super::store::{StoredClipFields, StoredLayer, StoredSwitcher};
use super::translation::{compiled_nested, compiled_placement};
use super::{
    AuthoredSceneSpec, Changes, Derived, DerivedEntries, Document, HolderId, InputValues, NestedAt,
    NestedPath, NestedPlacement, NodeId, Placement, PlacementAt, PlacementView, SceneId,
};
pub use coollab_formats::GridCell;
use coollab_formats::{
    Clip, GridColumnId, Layer, LayerId, Switcher, SwitcherSettings, layer_inputs,
    winning_clip_of_each_cell,
};
use egui_noodle::InputId;
use runtime::operations::prelude::WhileHidden;
use slots::prelude::Value;
use slots::{Interface, SlotId, SlotPath};
use std::collections::{BTreeMap, BTreeSet};
use table::AuthoredTable;
use utils::{OptionExt, Result, ResultExt, order_after_last, sorted_by_order};

/// A Switcher scene as the editor shows it.
pub struct SwitcherSource {
    pub(super) settings: SwitcherSettings,
    pub(super) layers: BTreeMap<LayerId, ProjectedLayer>,
    pub(super) clips: BTreeMap<NodeId, ProjectedClip>,
    /// The clip each cell holding one shows, as its Switcher compiles it.
    shown_in_cell: BTreeMap<GridCell, NodeId>,
    /// Where each placement nested in an input of a clip or a layer is, at any depth, by its id
    /// (`GraphSource::nested`): its path starts at the clip, or the layer.
    pub(super) nested: BTreeMap<NodeId, NestedAt>,
    /// As the document stored it when projected: what tells a clip or a layer that changed.
    stored: StoredSwitcher,
    /// The document's revision when what it compiles to, or its interface, last may have changed:
    /// what its `Scene`'s source hash covers of it, so a projection that changed nothing of it
    /// derives nothing again before translating it (`Document::derive_switcher_again`).
    pub(super) compiled_at: u64,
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

impl SwitcherSource {
    pub fn settings(&self) -> &SwitcherSettings {
        &self.settings
    }

    /// Where it sits among the authored scenes: listed by increasing order.
    pub(super) fn order(&self) -> f64 {
        self.stored.order
    }

    /// Whether `cell` is one of its cells: its layer and its column are there.
    pub fn has_cell(&self, cell: GridCell) -> bool {
        self.layers.contains_key(&cell.layer) && self.settings.column_index(cell.column).is_some()
    }

    /// The order of a column added on the right of the others.
    pub fn order_after_last_column(&self) -> f64 {
        order_after_last(self.stored.columns.values().map(|column| column.order))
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
        let layers = self.layers.iter().map(|(id, layer)| (*id, layer));
        sorted_by_order(layers, |(id, layer)| (layer.order, *id))
    }

    /// Its layers, bottom first, each with its order.
    pub fn layer_orders(&self) -> Vec<(LayerId, f64)> {
        (self.stacked_layers().into_iter())
            .map(|(id, layer)| (id, layer.order))
            .collect()
    }

    pub fn clips(&self) -> &BTreeMap<NodeId, ProjectedClip> {
        &self.clips
    }

    /// The clip `cell` shows: of two in it, after a merge of two sessions, the one its Switcher
    /// compiles (`coollab_formats::winning_clip_of_each_cell`).
    pub fn clip_shown_in(&self, cell: GridCell) -> Option<NodeId> {
        self.shown_in_cell.get(&cell).copied()
    }

    /// The clips in `cell`, by id: more than one only after a merge of two sessions.
    pub fn clips_in(&self, cell: GridCell) -> impl Iterator<Item = (NodeId, &ProjectedClip)> + '_ {
        (self.clips.iter())
            .filter(move |(_, clip)| clip.cell == cell)
            .map(|(id, clip)| (*id, clip))
    }

    /// Its clips in no cell of it, which show nowhere
    /// (`coollab_formats::Switcher::orphaned_clips`).
    pub fn orphaned_clips(&self) -> impl Iterator<Item = NodeId> + '_ {
        (self.clips.iter())
            .filter(|(_, clip)| !self.has_cell(clip.cell))
            .map(|(id, _)| *id)
    }

    /// Every id it holds: its clips', its layers', and those of the placements nested in them.
    pub fn ids(&self) -> impl Iterator<Item = HolderId> + '_ {
        (self.clips.keys().copied().map(HolderId::Node))
            .chain(self.layers.keys().copied().map(HolderId::Layer))
            .chain(self.nested.keys().copied().map(HolderId::Node))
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

    /// The placement `id`: a clip, or one nested in a clip or a layer.
    pub(super) fn placement_of(&self, id: NodeId) -> Option<&Placement> {
        match self.clips.get(&id) {
            Some(clip) => Some(&clip.placement),
            None => self.nested_placement(&self.nested.get(&id)?.path),
        }
    }

    /// The placement nested at `path`, from a clip or a layer.
    pub(super) fn nested_placement(&self, path: &NestedPath) -> Option<&Placement> {
        let (first, deeper) = path.inputs.split_first()?;
        let mut placement = &self.nested_in_inputs_of(path.root)?.get(first)?.placement;
        for input in deeper {
            placement = &placement.nested.get(input)?.placement;
        }
        Some(placement)
    }

    /// Where the placement `id` nested in an input is.
    pub fn nested_at(&self, id: NodeId) -> Option<&NestedAt> {
        self.nested.get(&id)
    }

    /// The clip or the layer `holder` is, or holds it, for a placement nested in one.
    pub fn root_of(&self, holder: HolderId) -> HolderId {
        (holder.node())
            .and_then(|node| self.nested_at(node))
            .map_or(holder, |at| at.path.root)
    }

    /// The placements nested in the inputs of `holder` - a clip, a layer, or a placement nested
    /// in either - by input.
    pub(super) fn nested_in_inputs_of(
        &self,
        holder: HolderId,
    ) -> Option<&BTreeMap<SlotId, NestedPlacement>> {
        let node = match holder {
            HolderId::Layer(layer) => return Some(&self.layers.get(&layer)?.nested),
            HolderId::Node(node) => node,
        };
        if let Some(clip) = self.clips.get(&node) {
            return Some(&clip.placement.nested);
        }
        let at = self.nested.get(&node)?;
        Some(&self.nested_placement(&at.path)?.nested)
    }

    /// One holding nothing, its settings not read yet: what a Switcher new to the projection is
    /// projected from.
    pub(super) fn empty() -> Self {
        Self {
            settings: SwitcherSettings {
                columns: Vec::new(),
                while_hidden: WhileHidden::default(),
            },
            layers: BTreeMap::new(),
            clips: BTreeMap::new(),
            shown_in_cell: BTreeMap::new(),
            nested: BTreeMap::new(),
            stored: StoredSwitcher::empty(),
            compiled_at: 0,
        }
    }

    /// It as the Switcher `scene`, in the form `coollab-formats` compiles
    /// ([`Document::to_switcher`]).
    pub(super) fn compiled(&self, scene: SceneId) -> Switcher {
        Switcher {
            scene,
            settings: self.settings.clone(),
            layers: (self.layers.iter())
                .map(|(id, layer)| layer.compiled(*id))
                .collect(),
            clips: self.clips.values().map(ProjectedClip::compiled).collect(),
        }
    }

    /// Whether `id` is one of its clips, its layers or the placements nested in them.
    fn holds(&self, id: HolderId) -> bool {
        match id {
            HolderId::Layer(layer) => self.layers.contains_key(&layer),
            HolderId::Node(node) => {
                self.clips.contains_key(&node) || self.nested.contains_key(&node)
            }
        }
    }

    /// The clip or the layer `holder` and the placements nested in it, by id; nothing when it
    /// holds no such clip or layer.
    fn ids_held_by(&self, holder: HolderId) -> Vec<HolderId> {
        if !self.holds(holder) {
            return Vec::new();
        }
        let nested = (self.nested.iter())
            .filter(|(_, at)| at.path.root == holder)
            .map(|(id, _)| HolderId::Node(*id));
        std::iter::once(holder).chain(nested).collect()
    }

    /// Every placement the clip or the layer `holder` holds: a clip's own, and those nested in it.
    fn placements_held_by(&self, holder: HolderId) -> Vec<&Placement> {
        match holder {
            HolderId::Layer(layer) => (self.layers.get(&layer).into_iter())
                .flat_map(|layer| layer.nested.values())
                .flat_map(|nested| nested.placement.placements())
                .collect(),
            HolderId::Node(clip) => (self.clips.get(&clip))
                .map(|clip| clip.placement.placements())
                .unwrap_or_default(),
        }
    }

    /// The clip or the layer `holder`, taken out with where the placements nested in it are.
    fn take_holder(&mut self, holder: HolderId) -> Option<TakenHolder> {
        let taken = match holder {
            HolderId::Layer(layer) => TakenHolder::Layer(self.layers.remove(&layer)?),
            HolderId::Node(clip) => TakenHolder::Clip(self.clips.remove(&clip)?),
        };
        self.nested.retain(|_, at| at.path.root != holder);
        Some(taken)
    }

    /// The outputs the placements of the clip or the layer `holder` feed their inputs from, read
    /// again through their pins, and each bound to what arrives at its inputs.
    fn bind_holder(&mut self, holder: HolderId) {
        let nested = match holder {
            HolderId::Layer(layer) => self.layers.get_mut(&layer).map(|layer| &mut layer.nested),
            HolderId::Node(clip) => {
                (self.clips.get_mut(&clip)).map(|clip| &mut clip.placement.nested)
            }
        };
        let Some(nested) = nested else {
            return;
        };
        resolve_outputs(nested, &self.nested);
        match holder {
            HolderId::Layer(_) => {
                for held in nested.values_mut() {
                    bind_placement(&mut held.placement);
                }
            }
            HolderId::Node(clip) => {
                if let Some(clip) = self.clips.get_mut(&clip) {
                    bind_placement(&mut clip.placement);
                }
            }
        }
    }

    /// The clip each cell shows, read again from its clips.
    fn index_shown_clips(&mut self) {
        self.shown_in_cell = winning_clip_of_each_cell(
            (self.clips.iter()).map(|(id, clip)| (clip.cell, clip.placement.id, *id)),
        );
    }

    /// Its clips, and the placements nested in its clips and its layers, placing one of
    /// `changed_scenes`, their pins read anew from `entries`, those nested in each with it.
    /// Returns the ids of the placements read anew.
    fn refresh_placing(
        &mut self,
        changed_scenes: &BTreeSet<SceneId>,
        entries: &DerivedEntries,
    ) -> Vec<NodeId> {
        if changed_scenes.is_empty() {
            return Vec::new();
        }
        let places_a_changed_scene = |placement: &Placement| {
            (placement.placements().iter()).any(|placement| {
                (placement.placed.scene()).is_some_and(|scene| changed_scenes.contains(&scene))
            })
        };
        let mut refreshed = Vec::new();
        let SwitcherSource {
            clips,
            layers,
            nested,
            ..
        } = self;
        let roots = (clips.values_mut().map(|clip| &mut clip.placement)).chain(
            (layers.values_mut())
                .flat_map(|layer| layer.nested.values_mut())
                .map(|nested| &mut nested.placement),
        );
        for placement in roots {
            if !places_a_changed_scene(placement) {
                continue;
            }
            refresh_placement(placement, entries, AuthoredSceneSpec::Switcher);
            resolve_outputs(&mut placement.nested, nested);
            bind_placement(placement);
            refreshed.extend(
                (placement.placements().iter()).map(|placement| NodeId::placing(placement.id)),
            );
        }
        refreshed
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

    /// It as the layer `id`, in the form `coollab-formats` compiles: not its values, which the
    /// runtime reads.
    fn compiled(&self, id: LayerId) -> Layer {
        Layer {
            id,
            name: self.name.clone(),
            order: self.order,
            nested: compiled_nested(&self.nested),
        }
    }
}

impl ProjectedClip {
    /// It in the form `coollab-formats` compiles.
    fn compiled(&self) -> Clip {
        Clip {
            cell: self.cell,
            placement: compiled_placement(&self.placement),
            while_hidden: self.while_hidden,
        }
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
        #[cfg(any(test, feature = "test-support"))]
        (self.scenes_translated).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let source = (self.switcher(scene))
            .with_internal_context(|| format!("compiling scene {scene}, which is no Switcher"))?;
        Ok(source.compiled(scene))
    }

    /// The Switcher scene `id` brought in line with what `read` says the document stores, from
    /// `previous`, its projection so far (`None` for a scene new to it): only its clips and its
    /// layers that changed are built again, and the placements in them that place one of
    /// `changed_scenes` read their pins anew. Notes in `changes` what changed, and forgets what is
    /// gone. Returns it, and what of it changed.
    pub(super) fn project_switcher(
        &mut self,
        id: SceneId,
        previous: Option<SwitcherSource>,
        read: SwitcherRead,
        changed_scenes: &BTreeSet<SceneId>,
        changes: &mut Changes,
    ) -> Result<(SwitcherSource, NodeChange)> {
        let is_new = previous.is_none();
        let mut source = previous.unwrap_or_else(SwitcherSource::empty);
        let diff = diff_switcher(&mut source.stored, read);
        let mut change = NodeChange::Layout;
        if diff.order || is_new {
            changes.scenes.insert(id);
        }
        if !diff.holders.is_empty() || diff.settings {
            changes.note_wires(id);
        }
        if diff.settings || is_new {
            source.settings = SwitcherSettings {
                columns: source.stored.ordered_columns(),
                while_hidden: source.stored.while_hidden,
            };
            // A layer's values' slots follow the columns.
            for layer in source.layers.values_mut() {
                layer.derived = Derived::of_own(layer_interface(&source.settings));
            }
            change = NodeChange::Graph;
        }
        for &holder in &diff.holders {
            let mut taken = source.take_holder(holder);
            let held_ids: Vec<HolderId> =
                (taken.iter()).flat_map(|taken| taken.ids(holder)).collect();
            let rebuilt = self.rebuild_holder(&mut source, holder, taken.as_mut())?;
            change = change.max(rebuilt);
            for gone in held_ids {
                if !source.holds(gone) {
                    self.forget_holder(gone, id);
                    changes.note_node(id, gone);
                }
            }
            for now in source.ids_held_by(holder) {
                self.scene_of.insert(now, id);
                changes.note_node(id, now);
            }
        }
        if diff.holders.iter().any(|holder| holder.node().is_some()) {
            source.index_shown_clips();
        }
        let refreshed = source.refresh_placing(changed_scenes, &self.entries);
        if !refreshed.is_empty() {
            change = change.max(NodeChange::Pins);
            self.interfaces_read.extend(refreshed);
        }
        if change >= NodeChange::Graph {
            source.compiled_at = self.revision;
        }
        Ok((source, change))
    }

    /// The clip or the layer `holder`, built again into `source` from what the document stores of
    /// it, what is derived of each placement in it carried over from `taken`, what it was, where
    /// it places the same scene. Nothing when it is gone. Returns what of its Switcher that
    /// changed.
    fn rebuild_holder(
        &mut self,
        source: &mut SwitcherSource,
        holder: HolderId,
        taken: Option<&mut TakenHolder>,
    ) -> Result<NodeChange> {
        // What its placements held for their tables, read by their versions as their values are.
        let held_tables: BTreeMap<NodeId, BTreeMap<SlotPath, AuthoredTable>> = (taken.iter())
            .flat_map(|taken| taken.placements())
            .map(|placement| {
                let tables = placement.values.values.tables.clone();
                (NodeId::placing(placement.id), tables)
            })
            .collect();
        let (entries, placed_in) = (&self.entries, AuthoredSceneSpec::Switcher);
        let mut at = Vec::new();
        let (kept, compiled_changed) = match holder {
            HolderId::Layer(layer) => {
                let Some(raw) = source.stored.layers.get(&layer) else {
                    return Ok(NodeChange::Pins);
                };
                let mut built = build_layer(raw, &source.settings, holder, &mut at)?;
                let held = match taken {
                    Some(TakenHolder::Layer(held)) => Some(held),
                    Some(TakenHolder::Clip(_)) | None => None,
                };
                let held_compiled = held.as_ref().map(|held| held.compiled(layer));
                let kept = match held {
                    Some(held) => carry_nested_derived(
                        &mut held.nested,
                        &mut built.nested,
                        entries,
                        placed_in,
                    ),
                    None => {
                        for nested in built.nested.values_mut() {
                            refresh_placement(&mut nested.placement, entries, placed_in);
                        }
                        false
                    }
                };
                source.layers.insert(layer, built);
                source.nested.extend(at);
                source.bind_holder(holder);
                let compiled = source.layers.get(&layer).map(|built| built.compiled(layer));
                (kept, held_compiled != compiled)
            }
            HolderId::Node(clip) => {
                let Some(raw) = source.stored.clips.get(&clip) else {
                    return Ok(NodeChange::Pins);
                };
                let mut built = build_clip(clip, raw, &mut at)?;
                let held = match taken {
                    Some(TakenHolder::Clip(held)) => Some(held),
                    Some(TakenHolder::Layer(_)) | None => None,
                };
                let held_compiled = held.as_ref().map(|held| held.compiled());
                let kept = carry_or_refresh(
                    held.map(|held| &mut held.placement),
                    &mut built.placement,
                    entries,
                    placed_in,
                );
                source.clips.insert(clip, built);
                source.nested.extend(at);
                source.bind_holder(holder);
                let compiled = source.clips.get(&clip).map(ProjectedClip::compiled);
                (kept, held_compiled != compiled)
            }
        };
        let none = BTreeMap::new();
        for placement in source.placements_held_by(holder) {
            let node = NodeId::placing(placement.id);
            let now = &placement.values.values.tables;
            let changed = changed_tables(held_tables.get(&node).unwrap_or(&none), now);
            if !changed.is_empty() {
                self.note_node_tables(node, changed);
            }
            if !kept {
                self.interfaces_read.insert(node);
            }
        }
        Ok(match (kept, compiled_changed) {
            (false, _) => NodeChange::Pins,
            (true, true) => NodeChange::Graph,
            (true, false) => NodeChange::Values,
        })
    }

    /// The placements of the Switcher `scene` placing one of `changed_scenes`, their pins read
    /// anew from the entries, those nested in each with it. Returns whether it held one.
    pub(super) fn refresh_switcher_placements(
        &mut self,
        scene: SceneId,
        changed_scenes: &BTreeSet<SceneId>,
    ) -> bool {
        let revision = self.revision;
        let entries = &self.entries;
        let Some(switcher) =
            (self.scenes.get_mut(&scene)).and_then(|scene| scene.source.switcher_source_mut())
        else {
            return false;
        };
        let refreshed = switcher.refresh_placing(changed_scenes, entries);
        if refreshed.is_empty() {
            return false;
        }
        switcher.compiled_at = revision;
        self.interfaces_read.extend(refreshed);
        true
    }
}

/// What of a Switcher the document stores, read again: all of it, or only the clips and the
/// layers an edit touched, each `None` once gone.
pub(super) enum SwitcherRead {
    Whole(StoredSwitcher),
    Holders(BTreeMap<HolderId, Option<serde_json::Value>>),
}

/// What of a Switcher [`diff_switcher`] found changed.
struct SwitcherDiff {
    /// Its clips and its layers added, changed or removed.
    holders: BTreeSet<HolderId>,
    /// Its columns, or what its clips setting none do while hidden.
    settings: bool,
    /// Where it sits among the authored scenes.
    order: bool,
}

/// What `read` changes of `stored`, which it then holds.
fn diff_switcher(stored: &mut StoredSwitcher, read: SwitcherRead) -> SwitcherDiff {
    match read {
        SwitcherRead::Whole(now) => {
            let clips = (stored.clips.keys().chain(now.clips.keys()))
                .filter(|clip| stored.clips.get(clip) != now.clips.get(clip))
                .map(|clip| HolderId::Node(*clip));
            let layers = (stored.layers.keys().chain(now.layers.keys()))
                .filter(|layer| stored.layers.get(layer) != now.layers.get(layer))
                .map(|layer| HolderId::Layer(*layer));
            let diff = SwitcherDiff {
                holders: clips.chain(layers).collect(),
                settings: stored.columns != now.columns || stored.while_hidden != now.while_hidden,
                order: stored.order != now.order,
            };
            *stored = now;
            diff
        }
        SwitcherRead::Holders(read) => {
            let holders = (read.into_iter())
                .filter(|(holder, now)| match *holder {
                    HolderId::Node(clip) => replace_stored(&mut stored.clips, clip, now.clone()),
                    HolderId::Layer(layer) => {
                        replace_stored(&mut stored.layers, layer, now.clone())
                    }
                })
                .map(|(holder, _)| holder)
                .collect();
            SwitcherDiff {
                holders,
                settings: false,
                order: false,
            }
        }
    }
}

/// Puts `now` at `key` in `stored`, removing what is there for `None`. Returns whether it changed.
fn replace_stored<K: Ord>(
    stored: &mut BTreeMap<K, serde_json::Value>,
    key: K,
    now: Option<serde_json::Value>,
) -> bool {
    if stored.get(&key) == now.as_ref() {
        return false;
    }
    match now {
        Some(now) => stored.insert(key, now),
        None => stored.remove(&key),
    };
    true
}

/// A clip or a layer taken out of its Switcher, to be built again.
enum TakenHolder {
    Layer(ProjectedLayer),
    Clip(ProjectedClip),
}

impl TakenHolder {
    /// Every placement it holds: a clip's own, and those nested in it.
    fn placements(&self) -> Vec<&Placement> {
        match self {
            TakenHolder::Layer(layer) => (layer.nested.values())
                .flat_map(|nested| nested.placement.placements())
                .collect(),
            TakenHolder::Clip(clip) => clip.placement.placements(),
        }
    }

    /// Its id, `holder`, and those of the placements nested in it.
    fn ids(&self, holder: HolderId) -> Vec<HolderId> {
        let placements = (self.placements().into_iter())
            .map(|placement| HolderId::Node(NodeId::placing(placement.id)));
        std::iter::once(holder).chain(placements).collect()
    }
}

/// Its interface: the values a layer of a Switcher of `settings` takes.
fn layer_interface(settings: &SwitcherSettings) -> Result<Interface> {
    Ok(Interface {
        inputs: layer_inputs(&settings.columns)?,
        outputs: Vec::new(),
    })
}

/// The layer `holder` as the document stores it, `raw`, in a Switcher of `settings`: nothing
/// derived of what is nested in it yet. Where each placement nested in it is goes onto `at`.
fn build_layer(
    raw: &serde_json::Value,
    settings: &SwitcherSettings,
    holder: HolderId,
    at: &mut Vec<(NodeId, NestedAt)>,
) -> Result<ProjectedLayer> {
    let StoredLayer {
        name,
        order,
        slot_values,
        owned,
    } = serde_json::from_value(raw.clone())
        .internal_context("a layer in the document is malformed")?;
    let path = NestedPath {
        root: holder,
        inputs: Vec::new(),
    };
    Ok(ProjectedLayer {
        name,
        order,
        slot_values,
        nested: nested_tree(nested_of(owned)?, holder, &path, at)?,
        derived: Derived::of_own(layer_interface(settings)),
    })
}

/// The clip `clip` as the document stores it, `raw`: nothing derived of it yet. Where each
/// placement nested in it is goes onto `at`.
fn build_clip(
    clip: NodeId,
    raw: &serde_json::Value,
    at: &mut Vec<(NodeId, NestedAt)>,
) -> Result<ProjectedClip> {
    let StoredClipFields { cell, while_hidden } = serde_json::from_value(raw.clone())
        .internal_context("a clip in the document is malformed")?;
    Ok(ProjectedClip {
        cell,
        placement: placement_with_nested(raw.clone(), clip, at)?,
        while_hidden,
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::super::{AuthoredIdMinter, Edit, input_id, new_scene_id};
    use super::*;
    use coollab_formats::{
        SELECTION_INPUT, TRANSITION_DURATION_INPUT, selection_input_id, selection_options,
    };
    use scene_format::EntryMetadata;
    use slots::SlotPath;
    use slots::prelude::{DurationValue, EnumValue, NumberValue};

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
        add_clip_placing(document, minter, (scene, cell), "generator.fs")
    }

    fn add_clip_placing(
        document: &mut Document,
        minter: &mut AuthoredIdMinter,
        (scene, cell): (SceneId, GridCell),
        file: &str,
    ) -> NodeId {
        let id = minter.mint();
        let kind = scene_kind(document, file);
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
        assert_eq!(
            switcher.clips[0].cell,
            GridCell {
                layer,
                column: columns[1]
            }
        );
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

        Edit::RemoveNode(first).apply(&mut document).unwrap();
        assert!(document.placement(first).is_none());
        Edit::RemoveLayer(layer).apply(&mut document).unwrap();
        assert!(document.placement(second).is_none());
        assert!(document.switcher(scene).unwrap().clips().is_empty());
    }

    /// A placement nested in a clip or a layer is shown by the clip or the layer holding it.
    #[test]
    fn what_a_clip_or_a_layer_holds_is_shown_by_it() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let (scene, layer, columns) = switcher(&mut document, &mut minter);
        let cell = GridCell {
            layer,
            column: columns[0],
        };
        let clip = add_clip(&mut document, &mut minter, scene, cell);
        for owner in [HolderId::Node(clip), HolderId::Layer(layer)] {
            let nested: NodeId = minter.mint();
            Edit::AddOwned {
                id: nested,
                owner,
                input: coollab_formats::blend_input(),
                output: egui_noodle::OutputId(0),
                kind: scene_kind(&mut document, "post.fs"),
                values_set_by_owner: BTreeMap::new(),
            }
            .apply(&mut document)
            .unwrap();
            assert_eq!(document.outermost_holder(nested), owner);
        }
    }

    /// A column set on a layer's selection is what the value store reads under the layer's id.
    #[test]
    fn a_layer_selection_set_on_its_values_is_what_the_value_store_reads() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let (scene, layer, _) = switcher(&mut document, &mut minter);
        let columns = document.switcher(scene).unwrap().settings().columns.clone();
        let second_column = Value::Enum(EnumValue::from_option(&selection_options(&columns)[2]));
        let node = HolderId::Layer(layer);
        Edit::SetSlotValue {
            id: node,
            input: input_id(SELECTION_INPUT),
            value: Some(second_column.clone()),
        }
        .apply(&mut document)
        .unwrap();

        let selection = SlotPath::of_slot(selection_input_id());
        let (read, misfit) = (document.input_values(node).unwrap())
            .unwired_value(&selection)
            .unwrap();
        assert!(misfit.is_none());
        assert_eq!(read.into_owned(), second_column);
        assert_eq!(document.scene_of(node), Some(scene));
    }

    /// A negative transition duration, which 2.0.0-alpha.6 let a layer hold, is read as none,
    /// saying so: its domain holds no negative duration.
    #[test]
    fn a_negative_transition_duration_is_read_as_none() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let (_, layer, _) = switcher(&mut document, &mut minter);
        let negative = Value::Duration(DurationValue::from_seconds_f64(-1.0));
        Edit::SetSlotValue {
            id: HolderId::Layer(layer),
            input: input_id(TRANSITION_DURATION_INPUT),
            value: Some(negative),
        }
        .apply(&mut document)
        .unwrap();

        let duration = SlotPath::of_slot(SlotId::new(TRANSITION_DURATION_INPUT).unwrap());
        let (read, misfit) = (document.input_values(HolderId::Layer(layer)).unwrap())
            .unwired_value(&duration)
            .unwrap();
        assert_eq!(read.into_owned(), Value::Duration(DurationValue(0)));
        assert!(misfit.is_some());
    }

    /// A value set on a layer, or on a clip, is the only thing projected again: the document is
    /// not read whole, and the Switcher is not translated again, which a change of what it
    /// compiles - a layer renamed - is.
    #[test]
    fn a_value_set_on_a_layer_or_a_clip_projects_only_it() {
        let (mut document, mut minter) = (Document::new(), AuthoredIdMinter::new().unwrap());
        let (scene, layer, columns) = switcher(&mut document, &mut minter);
        let cell = GridCell {
            layer,
            column: columns[0],
        };
        let clip = add_clip_placing(
            &mut document,
            &mut minter,
            (scene, cell),
            "float_then_image.fs",
        );
        // A graph, which a projection of the whole document translates again.
        Edit::AddScene {
            id: new_scene_id().unwrap(),
            name: "Graph".to_owned(),
            spec: AuthoredSceneSpec::Graph,
            metadata: EntryMetadata::default(),
        }
        .apply(&mut document)
        .unwrap();
        let translated_by = |document: &mut Document, edit: Edit| {
            let (revision, translated) = (document.revision(), document.scenes_translated());
            edit.apply(document).unwrap();
            assert_ne!(document.revision(), revision);
            document.scenes_translated() - translated
        };

        let columns = document.switcher(scene).unwrap().settings().columns.clone();
        let selection = Value::Enum(EnumValue::from_option(&selection_options(&columns)[1]));
        let select = Edit::SetSlotValue {
            id: HolderId::Layer(layer),
            input: input_id(SELECTION_INPUT),
            value: Some(selection),
        };
        assert_eq!(translated_by(&mut document, select), 0);
        let amount = Edit::SetSlotValue {
            id: clip.into(),
            input: input_id("amount"),
            value: Some(Value::Number(NumberValue(0.5))),
        };
        assert_eq!(translated_by(&mut document, amount), 0);
        let rename = Edit::RenameLayer {
            id: layer,
            name: "Renamed".to_owned(),
        };
        assert_eq!(translated_by(&mut document, rename), 1);
    }
}
