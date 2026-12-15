//! What is derived of each entry of the project, never stored: the `Scene` of each scene, which
//! the UiNodes placing it call, and the rule of each Brick playing simulation roles - declared at
//! once, reflected on a task, landing later - which a particle scene compiles and whose pins the
//! Rule UiNodes placing it draw. A scene whose interface is slow to read, an ISF's, is pending
//! likewise until a task derives it, keeping its last interface meanwhile.
//!
//! An entry read from a file, built in, or an authored table is derived from its source and the
//! assets it reads (a table's columns, never its cells), again when either changes, so an image
//! relinked under an ISF is read anew, and the scene compiles again the next time a graph placing
//! it is built. An authored scene is derived from its projected graph (`GraphScene`,
//! `ParticleScene`), again when it changes or an entry it places is derived again, after the
//! projection.

use super::dependencies::{CopiedModules, resolver_of};
use super::store::StoredScene;
use super::{Asset, AssetId, Dependencies, Document, EntrySource, Origin, SceneId};
use compiler::SharedModuleResolver;
use compiler::particles::{ParticleRule, RuleDeclaration};
use coollab_formats::ui_graph::{ParticleRole, particle_role};
use coollab_formats::{
    HeldRule, ParticleRules, ParticleScene, ParticleScenes, RuleId, RuleReflection,
};
use coollab_scenes::{CopySource, EntrySpot, LoadableScene, SceneCopySource, entry_spots};
use derivative::Derivative;
use runtime::TableId;
use scene_format::{FileOnDisk, Scene, SceneHashes, Scenes};
use slots::{Interface, LibraryEntryId, NoArchetype, OldPartName, Package};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::sync::Arc;
use utils::{Error, Result, internal_error, session_hash_with};

/// A hash of what an entry is derived from: its name, its source, and of
/// each asset it reads what the derived entry reads - where its file is, its
/// bytes' hash and its revision, bumped by a new file or a relink. Not where
/// the file is copied in from, nor who refreshed it: finishing a copy changes
/// neither what the entry reads nor its compile.
fn source_hash<Source: Hash>(
    name: &str,
    source: &Source,
    files: impl Iterator<Item = AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> u64 {
    session_hash_with(|hasher| {
        name.hash(hasher);
        source.hash(hasher);
        for id in files {
            assets
                .get(&id)
                .map(|asset| (asset.path(id), asset.content_hash, asset.revision))
                .hash(hasher);
        }
    })
}

/// The scene a UiNode calls, its files located on disk from the project's `assets` - none read
/// here - or, when reading its interface is slow work ([`interface_is_slow`]), the scene pending,
/// keeping `last`, its last interface, and what a task derives it from. Its compile waits for a
/// graph placing it. A Brick's imports resolve through `modules`, and each of its function inputs
/// places the copy `dependencies` resolve its default to. A scene that does not load says so on
/// the UiNodes placing it.
fn derive_scene(
    (id, name, copy_of): (SceneId, &str, CopyOf),
    source: &SceneCopySource<AssetId>,
    (dependencies, modules): (&Dependencies, &Arc<CopiedModules>),
    assets: &BTreeMap<AssetId, Asset>,
    (source_hash, last): (u64, Option<Arc<Interface>>),
) -> (Scene, Option<SceneToDerive>) {
    let on_disk = match locate_on_disk(name, source, assets) {
        Ok(on_disk) => on_disk,
        Err(error) => return (unloadable(id, name, source_hash, error), None),
    };
    let is_slow = interface_is_slow(&on_disk);
    let to_derive = SceneToDerive {
        id,
        name: name.to_owned(),
        copy_of,
        source_hash,
        source: on_disk.with_modules(resolver_of(modules, &dependencies.modules)),
        default_functions: dependencies.owned_entry_copies.clone(),
    };
    if !is_slow {
        return (to_derive.derive(), None);
    }
    let hashes = SceneHashes::of_whole_source(source_hash);
    let pending = Scene::pending(id, name, hashes, last)
        .with_owned_entry_copies(dependencies.owned_entry_copies.clone());
    (pending, Some(to_derive))
}

/// Whether reading the interface of `source` is slow work, never done on the UI thread
/// (`guidelines/GENERAL.md`): an ISF's parses its GLSL. The others' are read at once - a Brick's
/// parses no WGSL (`BrickSource`), an image's reads no pixel, a video's is every video's - so
/// they are never pending. See `344-ISF Interface on a Task.md`.
fn interface_is_slow<Location>(source: &SceneCopySource<Location>) -> bool {
    match source {
        SceneCopySource::Isf(_) => true,
        SceneCopySource::Image(_)
        | SceneCopySource::Video(_)
        | SceneCopySource::Table(_)
        | SceneCopySource::Brick(_)
        | SceneCopySource::BuiltIn(_) => false,
    }
}

/// `error`, of the scene `id` named `name`, as the scene that does not load.
fn unloadable(id: SceneId, name: &str, source_hash: u64, error: Error) -> Scene {
    let error = error
        .context(format!("the scene '{name}' does not load"))
        .fix("update it from where it came from, if that has a version that loads");
    Scene::unloadable(id, name, source_hash, error)
}

/// A copied scene whose interface is wanted: what the task deriving it takes, its files located.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
pub struct SceneToDerive {
    id: SceneId,
    name: String,
    copy_of: CopyOf,
    /// The hash of what it is derived from: a scene derived from anything else is stale.
    source_hash: u64,
    #[derivative(Debug = "ignore")]
    source: LoadableScene,
    default_functions: BTreeMap<LibraryEntryId, SceneId>,
}

impl SceneToDerive {
    /// Its scene, its interface read: slow for an ISF, so then never on the UI thread.
    fn derive(&self) -> Scene {
        let hashes = SceneHashes::of_whole_source(self.source_hash);
        let scene = Scene::from_source(self.id, &self.name, hashes, self.source.clone());
        let scene = match self.copy_of {
            // An older copy of a shipped entry is fixed by the library's version of it, not by
            // editing the copy as the format's fix says.
            CopyOf::ShippedEntry => scene.with_errors_mapped(|error| {
                const UPDATE: &str = "update it from the library";
                error
                    .with_fix_replaced_where_carrying::<NoArchetype>(UPDATE)
                    .with_fix_replaced_where_carrying::<OldPartName>(UPDATE)
            }),
            CopyOf::Other => scene,
        };
        scene.with_owned_entry_copies(self.default_functions.clone())
    }
}

/// What a scene is a copy of: what says how to fix what it writes the way an older build did
/// (`358-Renderer and Analyzer Folded into Modifier.md`).
#[derive(Clone, Copy, Debug)]
enum CopyOf {
    /// An entry of the library we ship (`Package::Coollab`), which the library updates.
    ShippedEntry,
    /// The user's: their library's, a file of theirs, their table.
    Other,
}

impl CopyOf {
    fn of(origin: Option<&Origin>) -> Self {
        match origin {
            Some(Origin::Library { entry, .. }) if entry.package == Package::Coollab => {
                Self::ShippedEntry
            }
            Some(Origin::Library { .. } | Origin::File { .. }) | None => Self::Other,
        }
    }
}

impl ToLand for SceneToDerive {
    type Worked = Scene;
    const WHAT: &str = "scene";

    fn id(&self) -> SceneId {
        self.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn work(&self) -> Scene {
        self.derive()
    }

    fn land(&self, document: &mut Document, scene: Scene) -> Result<Landed> {
        document.land_scene(self.source_hash, scene)
    }

    fn wanted(entries: &mut DerivedEntries) -> &mut Wanted<Self> {
        &mut entries.to_derive
    }
}

/// What a task works out of an entry off the UI thread, then lands in the document: a copied
/// scene's interface read ([`SceneToDerive`]), a rule reflected ([`RuleToReflect`]). A newer one
/// of its entry supersedes it (`319-Rule Reflection on a Task.md`).
pub trait ToLand: Send + Sized + 'static {
    /// What the task works out.
    type Worked: Send + 'static;

    /// What it works out of the entry, in a task's name and an error: "scene", "rule".
    const WHAT: &str;

    /// The entry it works out.
    fn id(&self) -> SceneId;

    /// What the entry is called.
    fn name(&self) -> &str;

    /// Works it out: slow, so never on the UI thread.
    fn work(&self) -> Self::Worked;

    /// Lands `worked` in `document` - dropped when the entry changed since -, then the UiNodes
    /// placing the entry read their pins anew.
    fn land(&self, document: &mut Document, worked: Self::Worked) -> Result<Landed>;

    /// Those wanted, of `entries`.
    fn wanted(entries: &mut DerivedEntries) -> &mut Wanted<Self>;
}

/// The entries whose work is wanted, for tasks to run: a newer one of an entry replaces the one
/// before.
#[derive(Clone, Debug)]
pub struct Wanted<T>(BTreeMap<SceneId, T>);

impl<T> Default for Wanted<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T: ToLand> Wanted<T> {
    fn insert(&mut self, to_land: T) {
        self.0.insert(to_land.id(), to_land);
    }

    fn remove(&mut self, entry: SceneId) {
        self.0.remove(&entry);
    }

    fn take(&mut self) -> Vec<T> {
        std::mem::take(&mut self.0).into_values().collect()
    }
}

/// `source`, each of its files located at the project's asset.
fn locate_on_disk(
    name: &str,
    source: &SceneCopySource<AssetId>,
    assets: &BTreeMap<AssetId, Asset>,
) -> Result<SceneCopySource<FileOnDisk>> {
    source.try_map_files(|file_name, id| {
        let asset = assets.get(id).ok_or_else(|| {
            internal_error!("the file '{file_name}' of '{name}' is not in the project")
        })?;
        Ok(FileOnDisk {
            path: asset.path(*id),
            content_hash: asset.content_hash,
        })
    })
}

/// What is derived of a project's copies and tables: the `Scene` of each scene, and each particle
/// rule declared, its reflection pending while a task reflects it again.
#[derive(Clone, Default)]
pub struct DerivedEntries {
    pub scenes: Scenes,
    /// Each authored particle scene that loads, as `scenes` holds it too: what a particle scene
    /// placing it inlines, a pack. One that does not load, in a cycle, is none.
    pub particle_scenes: ParticleScenes,
    pub rules: BTreeMap<RuleId, DerivedRule>,
    /// Where the menus list each entry ([`entry_spots`]),
    /// worked out again after every projection ([`Document::refresh_spots`]),
    /// never per frame.
    pub spots: BTreeMap<SceneId, Vec<EntrySpot>>,
    /// The rules whose reflection is wanted.
    to_reflect: Wanted<RuleToReflect>,
    /// The copied scenes whose interface is wanted, pending in `scenes`.
    to_derive: Wanted<SceneToDerive>,
}

/// A particle rule of the project: what a particle scene compiles, and the pins of the Rule
/// UiNodes placing it, those of its reflection in the dimension of the scene placing it. Declared
/// at once, and reflected again on a task whenever the scene of its entry is derived again.
#[derive(Clone)]
pub struct DerivedRule {
    pub name: String,
    /// What it declares, read at once - the conflicts of the particle scenes placing it are
    /// settled from it, in the command changing it - and its reflection; or why it does not load.
    pub rule: Result<HeldRule>,
    /// The hash of what it is reflected from: a reflection of anything else is stale.
    source_hash: u64,
}

impl DerivedRule {
    /// The hash of what it is declared and reflected from: changing whenever it does.
    pub fn source_hash(&self) -> u64 {
        self.source_hash
    }

    /// Whether its reflection is pending, on a task.
    pub fn is_pending(&self) -> bool {
        (self.rule.as_ref()).is_ok_and(|rule| rule.reflection.is_pending())
    }
}

/// A rule whose reflection is wanted: what the task reflecting it takes.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
pub struct RuleToReflect {
    id: RuleId,
    name: String,
    /// [`DerivedRule::source_hash`].
    source_hash: u64,
    #[derivative(Debug = "ignore")]
    declaration: Arc<RuleDeclaration>,
}

impl ToLand for RuleToReflect {
    type Worked = Result<Arc<ParticleRule>>;
    const WHAT: &str = "rule";

    fn id(&self) -> SceneId {
        self.id.entry()
    }

    fn name(&self) -> &str {
        &self.name
    }

    /// Its rule reflected (`ParticleRule::reflect`).
    fn work(&self) -> Result<Arc<ParticleRule>> {
        (ParticleRule::reflect(self.declaration.clone()))
            .map(Arc::new)
            .map_err(|error| does_not_load(&self.name, error))
    }

    fn land(&self, document: &mut Document, reflection: Self::Worked) -> Result<Landed> {
        document.land_rule_reflection(self.id, self.source_hash, reflection)
    }

    fn wanted(entries: &mut DerivedEntries) -> &mut Wanted<Self> {
        &mut entries.to_reflect
    }
}

/// Whether what a task worked out - a rule's reflection, a scene's interface - was still what its
/// entry is when it landed.
pub enum Landed {
    /// The entry holds it, and its UiNodes read their pins anew.
    Current,
    /// What it was worked out from is no longer what the entry is: dropped.
    Stale,
}

impl Document {
    /// Works out again where the menus list `entries` - every entry, for
    /// `None` - whose interface, declaration or metadata may have changed.
    pub(super) fn refresh_spots(&mut self, entries: Option<&BTreeSet<SceneId>>) {
        let ids: Vec<SceneId> = match entries {
            Some(entries) => entries.iter().copied().collect(),
            None => {
                self.entries.spots.clear();
                self.scenes.keys().copied().collect()
            }
        };
        for id in ids {
            let Some(scene) = self.scenes.get(&id) else {
                self.entries.spots.remove(&id);
                continue;
            };
            let rule = (self.entries.rules.get(&RuleId::of_entry(id)))
                .and_then(|rule| Some(rule.rule.as_ref().ok()?.declaration.as_ref()));
            // A rule's scene interface, as a library entry's: a particle scene's tabs come from
            // what it declares.
            let spots = (self.entries.scenes.latest_interface(id))
                .map(|interface| entry_spots(rule, interface, &scene.metadata))
                .unwrap_or_default();
            self.entries.spots.insert(id, spots);
        }
    }
}

impl Document {
    /// What is wanted of `T` since the last call, for tasks to work out, each landing with
    /// [`ToLand::land`].
    pub fn take_wanted<T: ToLand>(&mut self) -> Vec<T> {
        T::wanted(&mut self.entries).take()
    }

    /// Lands `reflection`, of the rule `id` as it was when `source_hash` hashed it - dropped when
    /// the rule changed since - then the UiNodes placing it read their pins anew. It settles no
    /// particle conflict: those are read from what the rule declares, settled when it changed.
    fn land_rule_reflection(
        &mut self,
        id: RuleId,
        source_hash: u64,
        reflection: Result<Arc<ParticleRule>>,
    ) -> Result<Landed> {
        if !self.entries.land_reflection(id, source_hash, reflection) {
            return Ok(Landed::Stale);
        }
        self.after_landing(id.entry())
    }

    /// Lands `scene`, derived as it was when `source_hash` hashed it - dropped when the copy
    /// changed since - then the UiNodes placing it read their pins anew.
    fn land_scene(&mut self, source_hash: u64, scene: Scene) -> Result<Landed> {
        let id = scene.id();
        let is_awaited = (self.entries.scenes.get(id)).is_ok_and(|pending| {
            pending.interface().is_pending() && pending.source_hash() == source_hash
        });
        if !is_awaited {
            return Ok(Landed::Stale);
        }
        self.entries.scenes.insert_keeping_compiles(scene);
        self.after_landing(id)
    }

    /// Once what a task worked out of the entry `entry` landed: the UiNodes placing it read their
    /// pins anew, and the scenes holding them are derived again.
    fn after_landing(&mut self, entry: SceneId) -> Result<Landed> {
        self.revision += 1;
        let placing = BTreeSet::from([entry]);
        let authored: Vec<SceneId> = self.authored_scenes().map(|(scene, ..)| scene).collect();
        let mut holding = BTreeSet::new();
        for scene in authored {
            if self.refresh_ui_nodes_of(scene, &placing)? {
                holding.insert(scene);
            }
        }
        self.refresh_authored_scenes(Some(&holding))?;
        holding.insert(entry);
        self.refresh_spots(Some(&holding));
        // Its UiNodes' function and Table inputs are known from now on.
        self.converge_owned_nodes_and_tables_unrecorded(None)?;
        Ok(Landed::Current)
    }

    /// Derives every scene and reflects every rule wanted, on this thread, landing each as its
    /// task would: for a test of the document, which has no tasks.
    #[cfg(any(test, feature = "test-support"))]
    pub fn land_wanted_on_this_thread(&mut self) -> Result<()> {
        self.land_on_this_thread::<SceneToDerive>()?;
        self.land_on_this_thread::<RuleToReflect>()
    }

    /// Each `T` wanted, worked out and landed on this thread.
    #[cfg(any(test, feature = "test-support"))]
    fn land_on_this_thread<T: ToLand>(&mut self) -> Result<()> {
        for to_land in self.take_wanted::<T>() {
            if let Landed::Stale = to_land.land(self, to_land.work())? {
                let name = to_land.name();
                return Err(internal_error!(
                    "'{name}' is stale as soon as it is worked out"
                ));
            }
        }
        Ok(())
    }
}

impl DerivedEntries {
    /// The name of the entry `entry`, a scene or a rule; `None` when it is
    /// not there.
    pub fn name(&self, entry: SceneId) -> Option<&str> {
        (self.scenes.name(entry)).or_else(|| {
            let rule = self.rules.get(&RuleId::of_entry(entry))?;
            Some(rule.name.as_str())
        })
    }

    /// The rules `ids`, as a particle scene places them: a scene placing a pending one is pending
    /// too ([`ParticleScene::interface_state`]).
    pub fn particle_rules(&self, ids: impl IntoIterator<Item = RuleId>) -> ParticleRules {
        (ids.into_iter())
            .filter_map(|id| Some((id, self.rules.get(&id)?.rule.clone())))
            .collect()
    }

    /// Lands `reflection`, of the rule `id` as it was when `source_hash` hashed it, held by the
    /// rule only when it is still what the rule is. Returns whether it was.
    fn land_reflection(
        &mut self,
        id: RuleId,
        source_hash: u64,
        reflection: Result<Arc<ParticleRule>>,
    ) -> bool {
        let Some(derived) = self.rules.get_mut(&id) else {
            return false;
        };
        let Ok(rule) = &mut derived.rule else {
            return false;
        };
        if derived.source_hash != source_hash || !rule.reflection.is_pending() {
            return false;
        }
        rule.reflection = RuleReflection::Done(reflection);
        true
    }

    /// The particle scenes among `ids`, as a particle scene placing them inlines them.
    pub fn particle_scenes_among(&self, ids: impl IntoIterator<Item = SceneId>) -> ParticleScenes {
        (ids.into_iter())
            .filter_map(|id| Some((id, self.particle_scenes.get(&id)?.clone())))
            .collect()
    }

    /// What a UiNode of `kind` placed in a particle scene is to its system.
    pub fn particle_role<A>(
        &self,
        kind: &coollab_formats::UiNodeKind<A>,
    ) -> ParticleRole<&ParticleScene> {
        let rules = self.particle_rules(kind.rule());
        particle_role(kind, &self.scenes, &rules, &self.particle_scenes)
    }
}

/// Brings `derived` in line with the copies and authored tables among
/// `stored`, each derived against `assets` again when what it is derived
/// from moved: the ids whose entry changed, gone ones included, for the
/// UiNodes placing them to read their pins anew.
pub(super) fn refresh_derived_entries(
    derived: &mut DerivedEntries,
    stored: &BTreeMap<SceneId, StoredScene>,
    assets: &BTreeMap<AssetId, Asset>,
) -> BTreeSet<SceneId> {
    let mut changed = remove_gone_entries(derived, stored);
    let modules = Arc::new(CopiedModules::of(stored));
    for (&id, entry) in stored {
        let table;
        let scene = match &entry.source {
            EntrySource::Copy(CopySource::Scene(scene)) => scene,
            EntrySource::AuthoredTable(authored) => {
                table = SceneCopySource::Table(authored.source(table_id(id)));
                &table
            }
            // No scene: the code importing it compiles it.
            EntrySource::Copy(CopySource::Module(_))
            | EntrySource::Graph(_)
            | EntrySource::Particles { .. } => continue,
        };
        let dependencies = &entry.dependencies;
        // The modules it reads are part of what it is derived from.
        let imports_hash = modules.hash_reached(&dependencies.modules);
        let files = scene.files_by_name().map(|(_, asset)| *asset);
        let derived_from = (scene, dependencies, imports_hash);
        let source_hash = source_hash(&entry.name, &derived_from, files, assets);
        if (derived.scenes.get(id)).is_ok_and(|known| known.source_hash() == source_hash) {
            continue;
        }
        want_rule_reflected(
            derived,
            (RuleId::of_entry(id), &entry.name, source_hash),
            scene,
            || resolver_of(&modules, &dependencies.modules),
        );
        let last = derived.scenes.latest_interface(id).cloned();
        let (derived_scene, to_derive) = derive_scene(
            (id, &entry.name, CopyOf::of(entry.origin())),
            scene,
            (dependencies, &modules),
            assets,
            (source_hash, last),
        );
        derived.scenes.insert_keeping_compiles(derived_scene);
        match to_derive {
            Some(to_derive) => derived.to_derive.insert(to_derive),
            None => derived.to_derive.remove(id),
        }
        changed.insert(id);
    }
    changed
}

/// Marks the rule pending, keeping its last reflection, and queues it for a task; removes it for a
/// scene that is no rule-playing Brick.
///
/// The rule is `id` of `scene`, named `name`, its imports resolved through `modules`, reflected
/// from what `source_hash` hashes. Its declaration is read at once, cheap, and so is a declaration
/// that does not load. A Brick whose blocks do not parse is no rule: its scene says why.
fn want_rule_reflected<Location>(
    derived: &mut DerivedEntries,
    (id, name, source_hash): (RuleId, &str, u64),
    scene: &SceneCopySource<Location>,
    modules: impl FnOnce() -> SharedModuleResolver,
) {
    let parsed = match scene {
        SceneCopySource::Brick(brick) => brick.parse().ok().filter(|parsed| parsed.is_rule()),
        SceneCopySource::Isf(_)
        | SceneCopySource::Image(_)
        | SceneCopySource::Video(_)
        | SceneCopySource::Table(_)
        | SceneCopySource::BuiltIn(_) => None,
    };
    derived.to_reflect.remove(id.entry());
    let last = (derived.rules.remove(&id))
        .and_then(|derived| derived.rule.ok()?.reflection.latest().cloned());
    let Some(parsed) = parsed else {
        return;
    };
    let rule = (parsed.declare_rule(&modules()))
        .map(Arc::new)
        .map_err(|error| does_not_load(name, error))
        .map(|declaration| {
            let to_reflect = RuleToReflect {
                id,
                name: name.to_owned(),
                source_hash,
                declaration: declaration.clone(),
            };
            derived.to_reflect.insert(to_reflect);
            HeldRule {
                declaration,
                reflection: RuleReflection::Pending { last },
            }
        });
    let derived_rule = DerivedRule {
        name: name.to_owned(),
        rule,
        source_hash,
    };
    derived.rules.insert(id, derived_rule);
}

/// `error`, of the rule `name`, saying the rule does not load and how to fix it.
fn does_not_load(name: &str, error: Error) -> Error {
    error
        .context(format!("the rule '{name}' does not load"))
        .fix("fix its file, then update the rule from it, or import the file again")
}

/// Removes from `derived` the scenes and the rules `stored` no longer holds
/// as such - a rule whose entry is no copy of a Brick - and returns their ids.
/// A Brick no longer playing a simulation role loses its rule as its scene is
/// derived again. Only copies and tables: an authored scene's `Scene` goes
/// only with the scene.
fn remove_gone_entries(
    derived: &mut DerivedEntries,
    stored: &BTreeMap<SceneId, StoredScene>,
) -> BTreeSet<SceneId> {
    let is_rule = |id: SceneId| {
        (stored.get(&id)).is_some_and(|entry| {
            matches!(
                entry.source,
                EntrySource::Copy(CopySource::Scene(SceneCopySource::Brick(_)))
            )
        })
    };
    let gone_scenes: BTreeSet<SceneId> = (derived.scenes.ids())
        .filter(|id| !stored.contains_key(id))
        .collect();
    for id in &gone_scenes {
        derived.scenes.remove(*id);
        derived.particle_scenes.remove(id);
        derived.to_derive.remove(*id);
    }
    let gone_rules: Vec<RuleId> = (derived.rules.keys().copied())
        .filter(|id| !is_rule(id.entry()))
        .collect();
    for id in &gone_rules {
        derived.rules.remove(id);
        derived.to_reflect.remove(id.entry());
    }
    (gone_scenes.into_iter())
        .chain(gone_rules.iter().map(|id| id.entry()))
        .collect()
}

/// Every entry read from a file, built in or an authored table `loro`
/// holds, derived, its rules declared and pending, for tasks to reflect, and so is each scene
/// whose interface is slow to read, for tasks to derive. The
/// authored scenes are derived by the projection, from their graphs: cheap,
/// their compile left for later.
pub fn derive_entries(loro: &loro::LoroDoc) -> Result<DerivedEntries> {
    let scenes = super::store::scenes(loro)?;
    let assets = super::store::assets(loro)?;
    let mut derived = DerivedEntries::default();
    refresh_derived_entries(&mut derived, &scenes, &assets);
    Ok(derived)
}

/// The id the tables store knows the authored table `scene` by.
pub fn table_id(scene: SceneId) -> TableId {
    TableId::from_raw(scene.raw())
}

#[cfg(test)]
mod tests {
    use super::super::test_support::entry_id;
    use super::super::{
        Dependencies, Document, Edit, Origin, PortableScene, SceneId, new_scene_id,
    };
    use coollab_formats::{BrickText, BuiltInSource};
    use coollab_scenes::{CopySource, SceneCopySource};
    use scene_format::EntryMetadata;
    use slots::NoArchetype;

    /// A project saved by a newer build names a built-in scene this one
    /// lacks: it still opens, the scene does not load, and says so on the
    /// UiNodes placing it.
    #[test]
    fn a_built_in_scene_this_build_lacks_does_not_load() {
        let mut document = Document::new();
        let id = new_scene_id().unwrap();
        let scene = PortableScene {
            name: "From the future".to_owned(),
            origin: None,
            dependencies: Dependencies::default(),
            metadata: EntryMetadata::default(),
            source: CopySource::Scene(SceneCopySource::BuiltIn(BuiltInSource {
                id: "table.from_the_future".to_owned(),
            })),
        };
        Edit::AddCopy { id, scene }.apply(&mut document).unwrap();
        let scene = document.compilable_scenes().get(id).unwrap();
        assert!(scene.interface().failure().is_some());
        assert!(document.interface(id).is_none());
    }

    /// A shipped Brick's older copy playing no archetype is fixed by updating it from the library;
    /// the user's own Brick by declaring the roles.
    #[test]
    fn a_shipped_copy_playing_no_archetype_is_updated_from_the_library() {
        const NO_ARCHETYPE: &str = r#"
```json5
{
    inputs: [{id: "x", type: "Number"}],
    outputs: [{id: "main", type: "Number"}],
}
```

```wgsl
fn main() -> f32 { return x(); }
```
"#;
        let mut document = Document::new();
        let fixes_of = |document: &mut Document, origin: Option<Origin>| {
            let id = new_scene_id().unwrap();
            let scene = PortableScene {
                name: "Old Brick".to_owned(),
                origin,
                dependencies: Dependencies::default(),
                metadata: EntryMetadata::default(),
                source: CopySource::Scene(SceneCopySource::Brick(BrickText::new(
                    NO_ARCHETYPE.to_owned(),
                ))),
            };
            Edit::AddCopy { id, scene }.apply(document).unwrap();
            let scene = document.compilable_scenes().get(id).unwrap();
            let error = scene.interface().failure().unwrap();
            assert!(error.find::<NoArchetype>().is_some());
            error.fixes().to_vec()
        };
        let shipped = Origin::Library {
            entry: entry_id("old.clbbrick"),
            version_hash: 0,
        };
        assert_eq!(
            fixes_of(&mut document, Some(shipped)),
            ["update it from the library"]
        );
        assert_ne!(
            fixes_of(&mut document, None),
            ["update it from the library"]
        );
    }

    /// A rule's reflection runs on a task, landing later: one landing after a newer edit of the
    /// rule is dropped, the rule staying pending until the newer one lands.
    #[test]
    fn a_reflection_landing_after_a_newer_edit_is_dropped() {
        use super::super::test_support::{
            SPRAY_POSITIONED, SPRAY_SIZED, copy, library, rule_entry,
        };
        use super::{Landed, RuleReflection, RuleToReflect, ToLand};
        use crate::document::NewVersion;
        use coollab_formats::RuleId;

        let mut document = Document::new();
        let spray = copy(&mut document, "spray.clbbrick");
        let edit_to = |document: &mut Document, text: &str| {
            let (entry, _) = rule_entry("spray.clbbrick", text);
            let version = NewVersion::of_entry(&entry);
            for edit in document
                .update_edits(vec![(spray, version)], &library())
                .unwrap()
            {
                edit.apply(document).unwrap();
            }
            let mut wanted = document.take_wanted::<RuleToReflect>();
            assert_eq!(wanted.len(), 1);
            wanted.remove(0)
        };
        let first = edit_to(&mut document, SPRAY_SIZED);
        let second = edit_to(&mut document, SPRAY_POSITIONED);
        fn reflection(document: &Document, spray: SceneId) -> &RuleReflection {
            let derived = &document.entries().rules[&RuleId::of_entry(spray)];
            &derived.rule.as_ref().unwrap().reflection
        }

        let landed = document
            .land_rule_reflection(first.id, first.source_hash, first.work())
            .unwrap();
        assert!(matches!(landed, Landed::Stale));
        assert!(reflection(&document, spray).is_pending());

        let landed = document
            .land_rule_reflection(second.id, second.source_hash, second.work())
            .unwrap();
        assert!(matches!(landed, Landed::Current));
        let RuleReflection::Done(Ok(rule)) = reflection(&document, spray) else {
            panic!("the second edit's reflection landed");
        };
        let inputs: Vec<&str> = (rule.interface().inputs.iter())
            .map(|input| input.contract.id.as_str())
            .collect();
        assert!(
            !inputs.contains(&"size"),
            "the first edit's input: {inputs:?}"
        );
    }
}
