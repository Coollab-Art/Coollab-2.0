//! What a copy depends on: the copies of the project its unwired function inputs place (its
//! default functions) and its code imports (its modules), stored on the copy as the `SceneId`s
//! they resolve to. The project resolves both through them, never through the library, so two
//! copies of one entry may resolve one reference to two copies - which "Update only this one" makes, splitting
//! the copy its UiNode places from the others. See `309-Default Functions.md` and
//! `312-Project Copy Dependencies.md`.

use super::{Document, EntryInProject, NodeId, SceneId, input_id};
use compiler::{ModulePath, ModuleResolver, ResolvedModule, SharedModuleResolver};
use coollab_scenes::{CopySource, LibraryEntryId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::sync::Arc;
use utils::{Result, session_hash_with};

/// The copies a copy resolves its default functions and its imports to.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct Dependencies {
    /// The copy each default function its inputs name places, by the library entry they name
    /// (`slots::InputSlot::default_function`): `"coollab::Disk"`.
    pub default_functions: BTreeMap<LibraryEntryId, SceneId>,
    /// The copy of each module its code imports, by its path: `"user::shapes"`.
    #[schemars(with = "BTreeMap<String, SceneId>")]
    pub modules: BTreeMap<ModulePath, SceneId>,
}

impl Dependencies {
    /// Every copy it names.
    pub fn ids(&self) -> impl Iterator<Item = SceneId> + '_ {
        (self.default_functions.values())
            .chain(self.modules.values())
            .copied()
    }

    /// The same, each copy named through `rename`.
    pub fn renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        for id in (self.default_functions.values_mut()).chain(self.modules.values_mut()) {
            *id = rename(*id);
        }
        self
    }
}

/// The module copies of a project, by id, which its Bricks' imports resolve through: a snapshot,
/// which the code read through it keeps until it is composed, off the UI thread.
#[derive(Default)]
pub(super) struct CopiedModules(BTreeMap<SceneId, CopiedModule>);

struct CopiedModule {
    text: Arc<str>,
    /// The copies its own imports resolve to, by path.
    imports: BTreeMap<ModulePath, SceneId>,
}

impl CopiedModules {
    /// Those of the copies among `entries`.
    pub(super) fn of<G>(entries: &BTreeMap<SceneId, EntryInProject<G>>) -> Self {
        let modules = (entries.iter())
            .filter_map(|(id, entry)| {
                let Some(CopySource::Module(module)) = entry.copy_source() else {
                    return None;
                };
                let module = CopiedModule {
                    text: module.text.clone(),
                    imports: entry.dependencies.modules.clone(),
                };
                Some((*id, module))
            })
            .collect();
        Self(modules)
    }

    /// A hash of what code importing `imports` reads of them: each module it reaches, its text
    /// and what it imports in turn. Within a session only.
    pub(super) fn hash_reached(&self, imports: &BTreeMap<ModulePath, SceneId>) -> u64 {
        let mut reached = BTreeSet::new();
        let mut to_visit: Vec<SceneId> = imports.values().copied().collect();
        while let Some(id) = to_visit.pop() {
            if !reached.insert(id) {
                continue;
            }
            if let Some(module) = self.0.get(&id) {
                to_visit.extend(module.imports.values().copied());
            }
        }
        session_hash_with(|hasher| {
            imports.hash(hasher);
            for id in &reached {
                let module = self.0.get(id);
                (id, module.map(|module| (&module.text, &module.imports))).hash(hasher);
            }
        })
    }
}

/// What the imports of one copy resolve through: the copies it stores, among the project's.
struct CopyImports {
    modules: Arc<CopiedModules>,
    imports: BTreeMap<ModulePath, SceneId>,
}

impl ModuleResolver for CopyImports {
    fn resolve(&self, path: &ModulePath) -> Result<Option<ResolvedModule<'_>>> {
        let module = (self.imports.get(path)).and_then(|id| self.modules.0.get(id));
        Ok(module.map(|module| ResolvedModule {
            wgsl: module.text.clone(),
            imports: Box::new(CopyImports {
                modules: self.modules.clone(),
                imports: module.imports.clone(),
            }),
        }))
    }
}

/// What code importing `imports`, of the project's `modules`, resolves them through.
pub(super) fn resolver_of(
    modules: &Arc<CopiedModules>,
    imports: &BTreeMap<ModulePath, SceneId>,
) -> SharedModuleResolver {
    SharedModuleResolver::new(CopyImports {
        modules: modules.clone(),
        imports: imports.clone(),
    })
}

impl Document {
    /// What the copy `id` depends on; `None` for an entry that is no copy, or not there.
    pub fn dependencies(&self, id: SceneId) -> Option<&Dependencies> {
        let entry = self.scenes.get(&id)?;
        entry.copy_source().map(|_| &entry.dependencies)
    }

    /// `ids`, and every copy they depend on, theirs included.
    pub fn with_dependencies(&self, ids: impl IntoIterator<Item = SceneId>) -> BTreeSet<SceneId> {
        let mut found = BTreeSet::new();
        let mut to_visit: Vec<SceneId> = ids.into_iter().collect();
        while let Some(id) = to_visit.pop() {
            if !found.insert(id) {
                continue;
            }
            if let Some(dependencies) = self.dependencies(id) {
                to_visit.extend(dependencies.ids());
            }
        }
        found
    }

    /// The entries the UiNode `node` runs: those it places, the modules their code imports, and
    /// the default functions its unwired inputs place, with everything those depend on. Each of
    /// them changing changes what it renders: a newer version of one is offered on it.
    pub fn entries_used_by(&self, node: NodeId) -> BTreeSet<SceneId> {
        let Some(placed) = self.node(node).map(|node| &node.payload) else {
            return BTreeSet::new();
        };
        let inputs = (placed.interface.iter()).flat_map(|interface| interface.inputs.iter());
        // Asked of every UiNode each frame: most have no function input to scan the wires for.
        let unwired_defaults: Vec<LibraryEntryId> =
            if inputs.clone().all(|input| input.default_function.is_none()) {
                Vec::new()
            } else {
                let wired = self.wired_inputs(node);
                inputs
                    .filter(|input| !wired.contains(&input_id(input.contract.id.as_str())))
                    .filter_map(|input| input.default_function.as_deref()?.parse().ok())
                    .collect()
            };
        let placed = placed.entries();
        // Not the placed entries' every dependency: a default behind a wired input runs nothing.
        let mut runs = Vec::new();
        for entry in &placed {
            let Some(dependencies) = self.dependencies(*entry) else {
                continue;
            };
            runs.extend(dependencies.modules.values());
            runs.extend(
                (unwired_defaults.iter())
                    .filter_map(|entry| dependencies.default_functions.get(entry)),
            );
        }
        let mut used = self.with_dependencies(runs);
        used.extend(placed);
        used
    }

    /// The entries the UiNode `node` runs ([`Self::entries_used_by`]) of which `updates` holds a
    /// newer version, those it places first: what an update of it brings, outermost first.
    pub fn outdated_entries_used_by<V>(
        &self,
        node: NodeId,
        updates: &BTreeMap<SceneId, V>,
    ) -> Vec<SceneId> {
        let placed = self.node(node).map(|node| node.payload.entries());
        let placed = placed.unwrap_or_default();
        let mut outdated: Vec<SceneId> = (self.entries_used_by(node).into_iter())
            .filter(|entry| updates.contains_key(entry))
            .collect();
        outdated.sort_by_key(|entry| !placed.contains(entry));
        outdated
    }

    /// The UiNodes running the entry `entry` ([`Self::entries_used_by`]): those an update of it
    /// changes.
    pub fn nodes_using(&self, entry: SceneId) -> Vec<NodeId> {
        (self.nodes())
            .map(|(id, _)| id)
            .filter(|id| self.entries_used_by(*id).contains(&entry))
            .collect()
    }

    /// The copies the UiNode `node` places that another UiNode runs too: what "only this one"
    /// splits it from ([`Self::own_copies_edits`]).
    pub fn copies_shared_by(&self, node: NodeId) -> BTreeSet<SceneId> {
        let placed = self.node(node).map(|node| node.payload.entries());
        (placed.unwrap_or_default().into_iter())
            .filter(|entry| self.dependencies(*entry).is_some())
            .filter(|entry| (self.nodes_using(*entry).iter()).any(|other| *other != node))
            .collect()
    }

    /// Whether "only this one" on the UiNode `node` has something to split it from: a copy it
    /// places another UiNode runs too ([`Self::copies_shared_by`]), or one of the `outdated` it
    /// runs.
    pub fn shares_copies(&self, node: NodeId, outdated: &[SceneId]) -> bool {
        !self.copies_shared_by(node).is_empty()
            || (outdated.iter())
                .flat_map(|entry| self.nodes_using(*entry))
                .any(|other| other != node)
    }

    /// The copies that follow their origin: each takes the newer version of its own origin, and
    /// of every copy it depends on, at once ([`Self::follow_edits`]).
    pub fn followed(&self) -> BTreeSet<SceneId> {
        (self.copies_and_tables())
            .filter(|(_, entry)| entry.follows_origin())
            .map(|(id, _)| id)
            .collect()
    }

    /// The copy `entry` and every copy it depends on, of which `updates` holds a newer version,
    /// `entry` first: what following its origin takes.
    pub fn outdated_entries_run_by<V>(
        &self,
        entry: SceneId,
        updates: &BTreeMap<SceneId, V>,
    ) -> Vec<SceneId> {
        let mut outdated: Vec<SceneId> = (self.with_dependencies([entry]).into_iter())
            .filter(|id| updates.contains_key(id))
            .collect();
        outdated.sort_by_key(|id| *id != entry);
        outdated
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{
        DISK_BRICK, OUTLINE_BRICK, brick_entry, entry_id, location, scene,
    };
    use super::super::{Edit, NewVersion, NodeIdMinter, Origin, UiNodeKind, output_id};
    use super::*;
    use coollab_formats::PlacedScene;
    use coollab_scenes::{LibraryEntry, SceneLibrary};
    use egui::Pos2;
    use egui_noodle::{InPin, OutPin, Wire};

    const BASE: &str = "fn base() -> f32 { return 0.25; }";
    const BASE_EDITED: &str = "fn base() -> f32 { return 0.125; }";
    const SHAPES: &str = r"import coollab::base::base;
fn ring(p: vec2f) -> f32 { return abs(length(p) - 0.5) - base(); }";

    /// A Brick computing `function` of a ring of `coollab::shapes`, which imports `coollab::base` in
    /// turn.
    fn ring_brick(function: &str) -> String {
        format!(
            r#"
```json5
{{
    inputs: [],
    parameter: {{id: "p", type: "Position2D"}},
    outputs: [{{id: "main", type: {{value_type: "SignedDistance"}}}}],
}}
```

```wgsl
import coollab::shapes::ring;
fn main(p: vec2f) -> f32 {{
    return {function};
}}
```
"#
        )
    }

    /// A library of the modules `coollab::base`, holding `base`, and `coollab::shapes`, of two
    /// Bricks importing `coollab::shapes`, `Ring` and `Thin Ring`, and of the Disk and the Outline.
    fn library_of_modules(base: &str) -> SceneLibrary {
        let mut library = SceneLibrary::new("nodes").unwrap();
        for (path, text) in [("Modules/base.wgsl", base), ("Modules/shapes.wgsl", SHAPES)] {
            library.add_or_replace_entry(LibraryEntry::of_module(&location(path), text).unwrap());
        }
        let modules = SharedModuleResolver::new(library.modules().as_ref().clone());
        for (path, function) in [
            ("Bricks/Ring.clbbrick", "ring(p)"),
            ("Bricks/Thin Ring.clbbrick", "ring(p) + 0.1"),
        ] {
            let text = ring_brick(function);
            let (entry, _) = LibraryEntry::of_brick(&location(path), &text, &modules).unwrap();
            library.add_or_replace_entry(entry);
        }
        library.add_or_replace_entry(brick_entry("Bricks/Disk.clbbrick", DISK_BRICK));
        library.add_or_replace_entry(brick_entry("Bricks/Outline.clbbrick", OUTLINE_BRICK));
        library
    }

    /// The project's copy of `library`'s `name`, added as placing it does.
    fn copy(document: &mut Document, library: &SceneLibrary, name: &str) -> SceneId {
        let entry = library.find(&entry_id(name)).unwrap();
        let version = NewVersion::of_entry(entry);
        let (id, edits) = document
            .copy_edits(entry.display_name(), version, library)
            .unwrap();
        apply(document, edits);
        id
    }

    fn apply(document: &mut Document, edits: Vec<Edit>) {
        for edit in edits {
            edit.apply(document).unwrap();
        }
    }

    /// A UiNode placing the project's entry `entry`.
    fn place(document: &mut Document, minter: &mut NodeIdMinter, entry: SceneId) -> NodeId {
        let id = minter.mint();
        Edit::AddNode {
            id,
            scene: scene(document),
            kind: UiNodeKind::Scene(PlacedScene::new(entry)),
            pos: Pos2::ZERO,
        }
        .apply(document)
        .unwrap();
        id
    }

    /// The copies of the library's `name` the project holds.
    fn copies_of(document: &Document, name: &str) -> Vec<SceneId> {
        (document.copies_and_tables())
            .filter(|(_, copy)| copy.origin().and_then(Origin::entry) == Some(&entry_id(name)))
            .map(|(id, _)| id)
            .collect()
    }

    /// The entry the UiNode `node` places.
    fn placed(document: &Document, node: NodeId) -> SceneId {
        document.node(node).unwrap().payload.scene().unwrap()
    }

    /// The copy of `module` the copy `id` imports.
    fn module_of(document: &Document, id: SceneId, module: &str) -> SceneId {
        document.dependencies(id).unwrap().modules[&module.parse().unwrap()]
    }

    /// The copy of `coollab::base` the copy `id` imports through `coollab::shapes`.
    fn base_of(document: &Document, id: SceneId) -> SceneId {
        module_of(
            document,
            module_of(document, id, "coollab::shapes"),
            "coollab::base",
        )
    }

    /// Placing a Brick copies the module it imports, and the module that one imports, once
    /// each, hidden; its copy loads through them. Placing a second Brick importing them copies
    /// nothing more.
    #[test]
    fn placing_a_brick_copies_the_modules_it_imports_once() {
        let library = library_of_modules(BASE);
        let mut document = Document::new();
        let ring = copy(&mut document, &library, "Bricks/Ring.clbbrick");
        let shapes = module_of(&document, ring, "coollab::shapes");
        let base = base_of(&document, ring);
        for module in [shapes, base] {
            assert!(!document.scene(module).unwrap().is_listed_in_project());
        }
        assert!(document.interface(ring).is_some());

        let thin = copy(&mut document, &library, "Bricks/Thin Ring.clbbrick");
        assert_eq!(module_of(&document, thin, "coollab::shapes"), shapes);
        assert_eq!(copies_of(&document, "Modules/shapes.wgsl"), [shapes]);
        assert_eq!(copies_of(&document, "Modules/base.wgsl"), [base]);
        assert!(document.interface(thin).is_some());

        // Its imports resolve through the copies it stores, and nothing else.
        let held = document.scene(thin).unwrap();
        Edit::UpdateCopy {
            id: thin,
            origin: held.origin().cloned(),
            metadata: held.metadata().clone(),
            source: held.copy_source().unwrap().clone(),
            dependencies: Dependencies::default(),
        }
        .apply(&mut document)
        .unwrap();
        let modules = Arc::new(CopiedModules::of(&document.scenes));
        let imports = &document.dependencies(thin).unwrap().modules;
        let shapes = "coollab::shapes".parse().unwrap();
        assert!(
            resolver_of(&modules, imports)
                .resolve(&shapes)
                .unwrap()
                .is_none()
        );
    }

    /// Two UiNodes placing one Brick, an inner module of which has a newer version: accepted
    /// on one only, that one runs a copy of its own, importing copies of the new version, and the
    /// other keeps running the old one; accepted for all, both run the one copy, updated.
    #[test]
    fn a_new_version_accepted_on_one_node_splits_the_entry() {
        let library = library_of_modules(BASE);
        let edited = library_of_modules(BASE_EDITED);
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let ring = copy(&mut document, &library, "Bricks/Ring.clbbrick");
        let first = place(&mut document, &mut minter, ring);
        let second = place(&mut document, &mut minter, ring);
        let old_base = base_of(&document, ring);
        let version = document.library_update(ring, &edited).unwrap();
        // The module's new version is the Brick's: never offered on its own.
        assert!(document.library_update(old_base, &edited).is_none());

        let mut split = Document::new();
        split.import(&[document.export()]).unwrap();
        let edits = split
            .update_only_edits(first, ring, version.clone(), &edited)
            .unwrap();
        apply(&mut split, edits);
        let updated = placed(&split, first);
        assert_ne!(updated, ring);
        assert_eq!(placed(&split, second), ring);
        let new_base = base_of(&split, updated);
        assert_ne!(new_base, old_base);
        assert!(split.entries_used_by(first).contains(&new_base));
        assert!(split.entries_used_by(second).contains(&old_base));
        assert!(split.interface(updated).is_some());

        let edits = document.update_edits(ring, version, &edited).unwrap();
        apply(&mut document, edits);
        assert_eq!(placed(&document, first), ring);
        assert_eq!(placed(&document, second), ring);
        assert_ne!(base_of(&document, ring), old_base);
    }

    /// Two UiNodes placing one Outline, whose default Disk has a newer version: accepted on one
    /// only, its Outline is a copy of its own resolving its default to a copy of the new Disk,
    /// while the other's still resolves it to the old one.
    #[test]
    fn two_nodes_resolve_one_default_to_two_copies() {
        let library = library_of_modules(BASE);
        let mut edited = library_of_modules(BASE);
        let wider = DISK_BRICK.replace("default: 0.5", "default: 0.75");
        edited.add_or_replace_entry(brick_entry("Bricks/Disk.clbbrick", &wider));
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let outline = copy(&mut document, &library, "Bricks/Outline.clbbrick");
        let first = place(&mut document, &mut minter, outline);
        let second = place(&mut document, &mut minter, outline);
        let old_disk = document.dependencies(outline).unwrap().default_functions
            [&entry_id("Bricks/Disk.clbbrick")];
        let version = document.library_update(old_disk, &edited).unwrap();
        let updates = BTreeMap::from([(old_disk, ())]);
        assert_eq!(
            document.outdated_entries_used_by(first, &updates),
            [old_disk]
        );

        let edits = document
            .update_only_edits(first, old_disk, version, &edited)
            .unwrap();
        apply(&mut document, edits);
        let split = placed(&document, first);
        assert_ne!(split, outline);
        assert_eq!(placed(&document, second), outline);
        let shape = slots::SlotId::new("shape").unwrap();
        let default_of = |entry: SceneId| {
            let scene = document.compilable_scenes().get(entry).unwrap();
            scene.default_function(&shape).unwrap()
        };
        assert_eq!(default_of(outline), old_disk);
        let new_disk = default_of(split);
        assert_ne!(new_disk, old_disk);
        assert_eq!(copies_of(&document, "Bricks/Disk.clbbrick").len(), 2);
        assert_eq!(document.nodes_using(new_disk), [first]);
    }

    /// The library of modules, its Disk's radius changed.
    fn with_a_wider_disk() -> SceneLibrary {
        let mut edited = library_of_modules(BASE);
        let wider = DISK_BRICK.replace("default: 0.5", "default: 0.75");
        edited.add_or_replace_entry(brick_entry("Bricks/Disk.clbbrick", &wider));
        edited
    }

    /// The copy the copy `outline` resolves its default Disk to.
    fn disk_of(document: &Document, outline: SceneId) -> SceneId {
        document.dependencies(outline).unwrap().default_functions[&entry_id("Bricks/Disk.clbbrick")]
    }

    /// A default function behind a wired input runs nothing: the UiNode does not run it, and its
    /// newer version is not offered on it.
    #[test]
    fn a_default_behind_a_wired_input_is_not_used() {
        let library = library_of_modules(BASE);
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let outline = copy(&mut document, &library, "Bricks/Outline.clbbrick");
        let node = place(&mut document, &mut minter, outline);
        let disk = disk_of(&document, outline);
        assert!(document.entries_used_by(node).contains(&disk));

        let ring = copy(&mut document, &library, "Bricks/Ring.clbbrick");
        let wired = place(&mut document, &mut minter, ring);
        Edit::AddWire(Wire {
            from: OutPin {
                node: wired,
                output: output_id("main"),
            },
            to: InPin {
                node,
                input: input_id("shape"),
            },
        })
        .apply(&mut document)
        .unwrap();
        assert_eq!(document.entries_used_by(node), BTreeSet::from([outline]));
        let updates = BTreeMap::from([(disk, ())]);
        assert!(document.outdated_entries_used_by(node, &updates).is_empty());
    }

    /// Following its origin, an Outline whose default Disk a UiNode also places resolves its
    /// default to a copy of the Disk's newer version: the Disk the other UiNode runs is never
    /// changed. Only the copies that follow are followed.
    #[test]
    fn following_resolves_a_shared_dependency_anew() {
        let library = library_of_modules(BASE);
        let edited = with_a_wider_disk();
        let mut document = Document::new();
        let outline = copy(&mut document, &library, "Bricks/Outline.clbbrick");
        let old_disk = disk_of(&document, outline);
        assert_eq!(
            copy(&mut document, &library, "Bricks/Disk.clbbrick"),
            old_disk
        );
        Edit::SetFollowsOrigin {
            scene: outline,
            follows: true,
        }
        .apply(&mut document)
        .unwrap();
        assert_eq!(document.followed(), BTreeSet::from([outline]));

        let version = document.library_update(old_disk, &edited).unwrap();
        let updates = BTreeMap::from([(old_disk, ())]);
        assert_eq!(
            document.outdated_entries_run_by(outline, &updates),
            [old_disk]
        );
        let edits = (document.follow_edits(outline, old_disk, version, &edited)).unwrap();
        apply(&mut document, edits);
        let new_disk = disk_of(&document, outline);
        assert_ne!(new_disk, old_disk);
        assert!(document.library_update(old_disk, &edited).is_some());
        assert!(document.library_update(new_disk, &edited).is_none());
    }

    /// Placing an entry again shares the copy of it resolving its dependencies as the library
    /// does now: of an Outline split from another by "Update only this one", the one whose Disk
    /// is the library's.
    #[test]
    fn placing_again_shares_the_copy_resolving_as_the_library_does() {
        let library = library_of_modules(BASE);
        let edited = with_a_wider_disk();
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let outline = copy(&mut document, &library, "Bricks/Outline.clbbrick");
        let first = place(&mut document, &mut minter, outline);
        place(&mut document, &mut minter, outline);
        let old_disk = disk_of(&document, outline);
        let version = document.library_update(old_disk, &edited).unwrap();
        let edits = (document.update_only_edits(first, old_disk, version, &edited)).unwrap();
        apply(&mut document, edits);
        let split = placed(&document, first);

        assert_eq!(
            copy(&mut document, &edited, "Bricks/Outline.clbbrick"),
            split
        );
        assert_eq!(
            copy(&mut document, &library, "Bricks/Outline.clbbrick"),
            outline
        );
        assert_eq!(copies_of(&document, "Bricks/Outline.clbbrick").len(), 2);
    }
}
