//! What a copy depends on: the copies of the project its unwired function inputs place (its
//! default functions) and its code imports (its modules), stored on the copy as the `SceneId`s
//! they resolve to - and what an authored scene depends on, the copies its image Inputs place.
//! The project resolves both through them, never through the library, so two copies of one entry
//! may resolve one reference to two copies - which "Update only this one" makes, splitting the
//! copy its UiNode places from the others. See `309-Default Functions.md` and
//! `312-Project Copy Dependencies.md`.

use super::{Document, EntryInProject, HolderId, NodeId, SceneId, UiNode, input_id};
use compiler::{
    GenericBindings, ModulePath, ModuleResolver, ResolvedModule, SharedModuleResolver,
    module_file_read_by,
};
use coollab_scenes::CopySource;
use serde::{Deserialize, Serialize};
use slots::{DefaultFunction, Dimension, LibraryEntryId};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::sync::Arc;
use utils::{Result, session_hash_with};

/// The copies a copy resolves its default functions and its imports to, and an authored scene
/// the default functions of its image Inputs
/// (`coollab_formats::InputDeclaration::stand_in_function`).
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct Dependencies {
    /// The copy of each library entry its nested and held placements place, by that
    /// entry: `"coollab::Disk"`.
    /// Those the default functions its inputs - or its image Inputs - name
    /// (`slots::InputSlot::default_function`), and the scenes its wires' bridges route them
    /// through (`slots::BridgeStep::entry`). Stored under its first name, which older builds read.
    #[serde(rename = "default_functions")]
    pub owned_entry_copies: BTreeMap<LibraryEntryId, SceneId>,
    /// The copies of each module its code imports, by its path: `"user::shapes"` - one, or the
    /// two files of a module written once per dimension.
    #[schemars(with = "BTreeMap<String, Vec<SceneId>>")]
    pub modules: BTreeMap<ModulePath, Vec<SceneId>>,
}

impl Dependencies {
    /// Every copy it names.
    pub fn ids(&self) -> impl Iterator<Item = SceneId> + '_ {
        (self.owned_entry_copies.values())
            .chain(self.modules.values().flatten())
            .copied()
    }

    /// The same, each copy named through `rename`.
    pub fn renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        for id in (self.owned_entry_copies.values_mut()).chain(self.modules.values_mut().flatten())
        {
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
    /// The dimension it is written for, for a file of a module written once per dimension.
    dimension: Option<Dimension>,
    /// The copies its own imports resolve to, by path.
    imports: BTreeMap<ModulePath, Vec<SceneId>>,
}

impl CopiedModules {
    /// Those of the copies among `entries`.
    pub(super) fn of<G, S>(entries: &BTreeMap<SceneId, EntryInProject<G, S>>) -> Self {
        let modules = (entries.iter())
            .filter_map(|(id, entry)| {
                let Some(CopySource::Module(module)) = entry.copy_source() else {
                    return None;
                };
                let module = CopiedModule {
                    text: module.text.clone(),
                    dimension: module.dimension,
                    imports: entry.dependencies.modules.clone(),
                };
                Some((*id, module))
            })
            .collect();
        Self(modules)
    }

    /// A hash of what code importing `imports` reads of them: each module it reaches, its text
    /// and what it imports in turn. Within a session only.
    pub(super) fn hash_reached(&self, imports: &BTreeMap<ModulePath, Vec<SceneId>>) -> u64 {
        let mut reached = BTreeSet::new();
        let mut to_visit: Vec<SceneId> = imports.values().flatten().copied().collect();
        while let Some(id) = to_visit.pop() {
            if !reached.insert(id) {
                continue;
            }
            if let Some(module) = self.0.get(&id) {
                to_visit.extend(module.imports.values().flatten().copied());
            }
        }
        session_hash_with(|hasher| {
            imports.hash(hasher);
            for id in &reached {
                let module = self.0.get(id);
                let module =
                    module.map(|module| (&module.text, &module.dimension, &module.imports));
                (id, module).hash(hasher);
            }
        })
    }
}

/// What the imports of one copy resolve through: the copies it stores, among the project's.
struct CopyImports {
    modules: Arc<CopiedModules>,
    imports: BTreeMap<ModulePath, Vec<SceneId>>,
}

impl ModuleResolver for CopyImports {
    fn resolve(
        &self,
        path: &ModulePath,
        bindings: &GenericBindings,
    ) -> Result<Option<ResolvedModule<'_>>> {
        let copies = (self.imports.get(path).into_iter().flatten())
            .filter_map(|id| self.modules.0.get(id))
            .map(|module| (module.dimension, module));
        let module = module_file_read_by(path, copies, bindings)?;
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
    imports: &BTreeMap<ModulePath, Vec<SceneId>>,
) -> SharedModuleResolver {
    SharedModuleResolver::new(CopyImports {
        modules: modules.clone(),
        imports: imports.clone(),
    })
}

impl Document {
    /// What the entry `id` depends on - a copy, or an authored scene whose Inputs place default
    /// functions -; `None` for one not there.
    pub fn dependencies(&self, id: SceneId) -> Option<&Dependencies> {
        Some(&self.scenes.get(&id)?.dependencies)
    }

    /// The project's entries the pins of `node` are read from: those it places, and every copy
    /// they depend on - what its pickers place while nothing is wired into them, which types
    /// them, among them.
    pub(super) fn entries_shaping_pins_of(&self, node: &UiNode) -> BTreeSet<SceneId> {
        let nested =
            (node.nested_placements()).filter_map(|placement| placement.placed.placed_entry());
        self.with_dependencies(node.placed_entry().into_iter().chain(nested))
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

    /// The entries the UiNode or the placement `node` runs: those it places, the modules their
    /// code imports, and the default functions its unwired inputs place, with everything those
    /// depend on - and those of what it holds ([`Self::placements_inside`]), which run inside it. Each of
    /// them changing changes what it renders: a newer version of one is offered on it.
    pub fn entries_used_by(&self, node: NodeId) -> BTreeSet<SceneId> {
        let mut used = self.entries_used_by_itself(node);
        for held in self.placements_inside(node) {
            used.extend(self.entries_used_by_itself(held));
        }
        used
    }

    /// The placements nested in `node`, the steps of the bridges of the wires into it, and the
    /// placements nested in them, at any depth, outermost first: what runs inside it.
    pub fn placements_inside(&self, node: NodeId) -> Vec<NodeId> {
        let mut held = Vec::new();
        let steps = (self.bridge_steps_into(node).into_iter()).map(|(_, step)| step);
        for holder in std::iter::once(node).chain(steps) {
            if holder != node {
                held.push(holder);
            }
            held.extend(
                (self.nested_in(holder).into_iter())
                    .filter_map(HolderId::node)
                    .filter(|it| *it != holder),
            );
        }
        held
    }

    /// [`Self::entries_used_by`] `node`, without what it holds.
    fn entries_used_by_itself(&self, node: NodeId) -> BTreeSet<SceneId> {
        let Some(derived) = self.derived(node) else {
            return BTreeSet::new();
        };
        let inputs =
            (derived.interface().into_iter()).flat_map(|interface| interface.inputs.iter());
        // Asked of every UiNode each frame: most have no function input to scan the wires for.
        let unwired_defaults: Vec<&LibraryEntryId> =
            if inputs.clone().all(|input| input.default_entry().is_none()) {
                Vec::new()
            } else {
                let wired = self.wired_inputs(node);
                inputs
                    .filter(|input| !wired.contains(&input_id(input.contract.id.as_str())))
                    .filter_map(|input| input.default_function.as_ref())
                    .flat_map(DefaultFunction::entries)
                    .collect()
            };
        let placed = self
            .placement(node)
            .and_then(|placed| placed.placed_entry());
        // Not the placed entry's every dependency: a default behind a wired input runs nothing.
        let mut runs = Vec::new();
        if let Some(dependencies) = placed.and_then(|entry| self.dependencies(entry)) {
            runs.extend(dependencies.modules.values().flatten());
            runs.extend(
                (unwired_defaults.iter())
                    .filter_map(|entry| dependencies.owned_entry_copies.get(*entry)),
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
        // Asked of every UiNode each frame: with nothing outdated, nothing to look up.
        if updates.is_empty() {
            return Vec::new();
        }
        let placed = self
            .node(node)
            .and_then(|node| node.payload.node.placed_entry());
        let mut outdated: Vec<SceneId> = (self.entries_used_by(node).into_iter())
            .filter(|entry| updates.contains_key(entry))
            .collect();
        outdated.sort_by_key(|entry| placed != Some(*entry));
        outdated
    }

    /// Whether the UiNode `node` runs an entry of which `updates` holds a newer version: whether
    /// [`Self::outdated_entries_used_by`] finds any, without collecting them.
    pub fn runs_outdated<V>(&self, node: NodeId, updates: &BTreeMap<SceneId, V>) -> bool {
        !updates.is_empty()
            && (self.entries_used_by(node).iter()).any(|entry| updates.contains_key(entry))
    }

    /// The UiNodes running one of `entries` ([`Self::entries_used_by`]): those an update of them
    /// changes. What a UiNode holds counts as it, which runs it.
    pub fn nodes_using_any(&self, entries: &[SceneId]) -> Vec<NodeId> {
        (self.nodes())
            .map(|(id, _)| id)
            .filter(|id| {
                let used = self.entries_used_by(*id);
                entries.iter().any(|entry| used.contains(entry))
            })
            .collect()
    }

    /// Whether "only this one" on the UiNode `node` has something to split it from: another
    /// UiNode runs one of the `outdated` entries it runs.
    pub fn shares_outdated(&self, node: NodeId, outdated: &[SceneId]) -> bool {
        (self.nodes_using_any(outdated).into_iter()).any(|other| other != node)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{
        DISK_BRICK, OUTLINE_BRICK, brick_entry, entry_id, location, scene,
    };
    use super::super::{AuthoredIdMinter, Edit, NewVersion, Origin, StoredKind, output_id};
    use super::*;

    use coollab_scenes::{LibraryEntry, SceneLibrary};
    use egui::Pos2;
    use egui_noodle::{InPin, OutPin, Wire};

    const BASE: &str = "fn base() -> f32 { return 0.25; }";
    const BASE_EDITED: &str = "fn base() -> f32 { return 0.125; }";
    const SHAPES: &str = r"import coollab::base::base;
fn ring(p: vec2f) -> f32 { return abs(length(p) - 0.5) - base(); }";

    /// A Brick computing `function` of a ring of `coollab::shapes`, which imports
    /// `coollab::base` in turn.
    fn ring_brick(function: &str) -> String {
        format!(
            r#"
```json5
{{
    inputs: [],
    outputs: [{{id: "main", type: {{parameters: ["Position2D"], returns: "SignedDistance"}}, role: "generator.output"}}],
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

    /// The library's version of the copy `scene`, newer than the copy's.
    fn library_version(document: &Document, scene: SceneId, library: &SceneLibrary) -> NewVersion {
        let update = document.library_update(scene, library).unwrap();
        NewVersion::of_entry(library.find(update.entry().unwrap()).unwrap())
    }

    fn apply(document: &mut Document, edits: Vec<Edit>) {
        for edit in edits {
            edit.apply(document).unwrap();
        }
    }

    /// A UiNode placing the project's entry `entry`.
    fn place(document: &mut Document, minter: &mut AuthoredIdMinter, entry: SceneId) -> NodeId {
        let id = minter.mint();
        Edit::AddNode {
            id,
            scene: scene(document),
            kind: StoredKind::placing_scene(entry),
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
        document.node(node).unwrap().payload.node.scene().unwrap()
    }

    /// The copy of `module` the copy `id` imports.
    fn module_of(document: &Document, id: SceneId, module: &str) -> SceneId {
        document.dependencies(id).unwrap().modules[&module.parse().unwrap()][0]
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
                .resolve(&shapes, &GenericBindings::default())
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
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let ring = copy(&mut document, &library, "Bricks/Ring.clbbrick");
        let first = place(&mut document, &mut minter, ring);
        let second = place(&mut document, &mut minter, ring);
        let old_base = base_of(&document, ring);
        let version = library_version(&document, ring, &edited);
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

        let edits = document
            .update_edits(vec![(ring, version)], &edited)
            .unwrap();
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
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let outline = copy(&mut document, &library, "Bricks/Outline.clbbrick");
        let first = place(&mut document, &mut minter, outline);
        let second = place(&mut document, &mut minter, outline);
        let old_disk = document.dependencies(outline).unwrap().owned_entry_copies
            [&entry_id("Bricks/Disk.clbbrick")];
        let version = library_version(&document, old_disk, &edited);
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
        assert_eq!(document.nodes_using_any(&[new_disk]), [first]);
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
        document.dependencies(outline).unwrap().owned_entry_copies
            [&entry_id("Bricks/Disk.clbbrick")]
    }

    /// A default function behind a wired input runs nothing: the UiNode does not run it, and its
    /// newer version is not offered on it.
    #[test]
    fn a_default_behind_a_wired_input_is_not_used() {
        let library = library_of_modules(BASE);
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let outline = copy(&mut document, &library, "Bricks/Outline.clbbrick");
        let node = place(&mut document, &mut minter, outline);
        let disk = disk_of(&document, outline);
        assert!(document.entries_used_by(node).contains(&disk));

        let ring = copy(&mut document, &library, "Bricks/Ring.clbbrick");
        let wired = place(&mut document, &mut minter, ring);
        Edit::AddWire {
            wire: Wire {
                from: OutPin {
                    node: wired,
                    output: output_id("main"),
                },
                to: InPin {
                    node,
                    input: input_id("shape"),
                },
            },
            conversion: None,
        }
        .apply(&mut document)
        .unwrap();
        assert_eq!(document.entries_used_by(node), BTreeSet::from([outline]));
        let updates = BTreeMap::from([(disk, ())]);
        assert!(document.outdated_entries_used_by(node, &updates).is_empty());
    }

    /// Placing an entry again shares the copy of it resolving its dependencies as the library
    /// does now: of an Outline split from another by "Update only this one", the one whose Disk
    /// is the library's.
    #[test]
    fn placing_again_shares_the_copy_resolving_as_the_library_does() {
        let library = library_of_modules(BASE);
        let edited = with_a_wider_disk();
        let mut minter = AuthoredIdMinter::new().unwrap();
        let mut document = Document::new();
        let outline = copy(&mut document, &library, "Bricks/Outline.clbbrick");
        let first = place(&mut document, &mut minter, outline);
        place(&mut document, &mut minter, outline);
        let old_disk = disk_of(&document, outline);
        let version = library_version(&document, old_disk, &edited);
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
