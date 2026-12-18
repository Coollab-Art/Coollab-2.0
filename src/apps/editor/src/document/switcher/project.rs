use super::{ProjectedClip, ProjectedLayer, SwitcherSource};
use crate::document::derived::refresh_placement;
use crate::document::projection::{
    NodeChange, bind_placement, carry_nested_derived, carry_or_refresh, changed_tables, nested_of,
    nested_tree, placement_with_nested, resolve_outputs,
};
use crate::document::store::{StoredClipFields, StoredLayer, StoredSwitcher};
use crate::document::{
    AuthoredSceneSpec, Changes, Derived, DerivedEntries, Document, HolderId, NestedAt, NestedPath,
    NodeId, Placement, SceneId,
};
use coollab_formats::{SwitcherSettings, layer_inputs, winning_clip_of_each_cell};
use runtime::operations::prelude::WhileHidden;
use slots::{Interface, SlotPath};
use std::collections::{BTreeMap, BTreeSet};
use table::AuthoredTable;
use utils::{Result, ResultExt};

impl SwitcherSource {
    /// One holding nothing, its settings not read yet: what a Switcher new to the projection is
    /// projected from.
    pub(in crate::document) fn empty() -> Self {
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

impl Document {
    /// The Switcher scene `id` brought in line with what `read` says the document stores, from
    /// `previous`, its projection so far (`None` for a scene new to it): only its clips and its
    /// layers that changed are built again, and the placements in them that place one of
    /// `changed_scenes` read their pins anew. Notes in `changes` what changed, and forgets what is
    /// gone. Returns it, and what of it changed.
    pub(in crate::document) fn project_switcher(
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
    pub(in crate::document) fn refresh_switcher_placements(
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
pub(in crate::document) enum SwitcherRead {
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
