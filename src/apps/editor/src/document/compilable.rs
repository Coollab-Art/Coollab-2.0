//! What is derived of each entry of the project, never stored: the `Scene` of each scene, which
//! the UiNodes placing it call, and the rule of each Brick playing simulation roles - declared at
//! once, reflected on a task, landing later - which a particle scene compiles and whose pins the
//! Rule UiNodes placing it draw.
//!
//! An entry read from a file, built in, or an authored table is derived from its source and the
//! assets it reads (a table's columns, never its cells), again when either changes, so an image
//! relinked under an ISF is read anew, and the scene compiles again the next time a graph placing
//! it is built. An authored scene is derived from its projected graph (`GraphScene`,
//! `ParticleScene`), again when it changes or an entry it places is derived again, after the
//! projection.

use super::dependencies::{CopiedModules, resolver_of};
use super::store::StoredScene;
use super::{
    Asset, AssetId, AuthoredSceneSpec, Dependencies, Document, EntrySource, NodeId,
    SceneId,
};
use compiler::SharedModuleResolver;
use compiler::particles::{ParticleRule, RuleDeclaration};
use coollab_formats::ui_graph::{ParticleRole, particle_role};
use coollab_formats::{
    GraphScene, HeldRule, ParsedBrick, ParticleRules, ParticleScene, ParticleScenes, RuleId,
    UiNodeKind,
};
use coollab_scenes::{CopySource, EntrySpot, SceneCopySource, entry_spots};
use runtime::TableId;
use scene_format::{FileOnDisk, Scene, SceneHashes, Scenes};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::Hash;
use std::sync::Arc;
use utils::{Error, OptionExt, Result, internal_error, session_hash_with, user_error};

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

/// The scene a UiNode calls, its files located on disk from the project's
/// `assets` - none read here, so it is cheap for an image, and only parses
/// for an ISF or a Brick: its compile waits for a graph placing it. A Brick's
/// imports resolve through `modules`, and each of its function inputs places
/// the copy `dependencies` resolve its default to. A scene that does
/// not load says so on the UiNodes placing it.
fn derive_scene(
    (id, name): (SceneId, &str),
    source: &SceneCopySource<AssetId>,
    (dependencies, modules): (&Dependencies, &Arc<CopiedModules>),
    assets: &BTreeMap<AssetId, Asset>,
    source_hash: u64,
) -> Scene {
    let loaded = locate_on_disk(name, source, assets).and_then(|on_disk| {
        let on_disk = on_disk.with_modules(resolver_of(modules, &dependencies.modules));
        let scene =
            Scene::from_source(id, name, SceneHashes::of_whole_source(source_hash), on_disk);
        let default_functions = (scene.interface()?.inputs.iter())
            .filter_map(|input| {
                let copy = dependencies
                    .default_functions
                    .get(input.default_function.as_ref()?)?;
                Some((input.contract.id.clone(), *copy))
            })
            .collect();
        Ok(scene.resolving_defaults_to(default_functions))
    });
    loaded.unwrap_or_else(|error| {
        let error = error
            .context(format!("the scene '{name}' does not load"))
            .fix("update it from where it came from, if that has a version that loads");
        Scene::unloadable(id, name, source_hash, error)
    })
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
    /// The rules whose reflection is wanted, for a task to run: a newer one of a rule replaces
    /// the one before.
    to_reflect: BTreeMap<RuleId, RuleToReflect>,
    /// The latest reflections, by what each is reflected from ([`DerivedRule::source_hash`]): a
    /// rule back to a version reflected recently - an undo, a redo - lands at once, with no task.
    reflections: RecentReflections,
}

/// A particle rule of the project: what a particle scene compiles, and the pins of the Rule
/// UiNodes placing it, those of its reflection in the dimension of the scene placing it. Declared
/// at once, and reflected again on a task whenever the scene of its entry is derived again.
#[derive(Clone)]
pub struct DerivedRule {
    pub name: String,
    /// What it declares, read at once - the conflicts of the particle scenes placing it are
    /// settled from it, in the command changing it - or why it does not load.
    pub declaration: Result<Arc<RuleDeclaration>>,
    pub reflection: RuleReflection,
    /// The hash of what it is reflected from: a reflection of anything else is stale.
    source_hash: u64,
}

impl DerivedRule {
    /// It, as the particle scenes placing it read it; why it does not load.
    pub fn held(&self) -> Result<HeldRule> {
        Ok(HeldRule {
            declaration: self.declaration.clone()?,
            reflection: self.reflection.known().cloned(),
        })
    }
}

/// Where a rule's reflection stands.
#[derive(Clone)]
pub enum RuleReflection {
    /// Being reflected on a task, its UiNodes and its particle scenes reading its last reflection
    /// meanwhile - none for a rule never reflected yet - so its pins do not flicker while its file
    /// is edited. A particle scene placing it compiles once it lands.
    Pending {
        last: Option<Result<Arc<ParticleRule>>>,
    },
    /// Reflected, or why it does not load.
    Done(Result<Arc<ParticleRule>>),
}

impl RuleReflection {
    pub fn is_pending(&self) -> bool {
        matches!(self, RuleReflection::Pending { .. })
    }

    /// The reflection its UiNodes read: its last one while pending; `None` for a rule never
    /// reflected yet.
    pub fn known(&self) -> Option<&Result<Arc<ParticleRule>>> {
        match self {
            RuleReflection::Pending { last } => last.as_ref(),
            RuleReflection::Done(rule) => Some(rule),
        }
    }

    fn into_known(self) -> Option<Result<Arc<ParticleRule>>> {
        match self {
            RuleReflection::Pending { last } => last,
            RuleReflection::Done(rule) => Some(rule),
        }
    }
}

/// The reflections landed last, a bounded number, by what each is reflected from.
#[derive(Clone, Default)]
struct RecentReflections(VecDeque<(u64, Result<Arc<ParticleRule>>)>);

/// How many reflections [`RecentReflections`] keeps: the versions of the rules an undo or a redo
/// of the last edits goes back to.
const RECENT_REFLECTIONS: usize = 64;

impl RecentReflections {
    fn get(&self, source_hash: u64) -> Option<&Result<Arc<ParticleRule>>> {
        (self.0.iter())
            .find(|(hash, _)| *hash == source_hash)
            .map(|(_, reflection)| reflection)
    }

    /// Keeps `reflection`, of what `source_hash` hashes, forgetting the oldest beyond
    /// [`RECENT_REFLECTIONS`].
    fn insert(&mut self, source_hash: u64, reflection: Result<Arc<ParticleRule>>) {
        self.0.retain(|(hash, _)| *hash != source_hash);
        self.0.push_back((source_hash, reflection));
        if self.0.len() > RECENT_REFLECTIONS {
            self.0.pop_front();
        }
    }
}

/// A rule whose reflection is wanted: what the task reflecting it takes.
#[derive(Clone)]
pub struct RuleToReflect {
    pub id: RuleId,
    name: String,
    /// [`DerivedRule::source_hash`].
    pub source_hash: u64,
    declaration: Arc<RuleDeclaration>,
}

impl std::fmt::Debug for RuleToReflect {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuleToReflect")
            .field("name", &self.name)
            .field("id", &self.id)
            .finish()
    }
}

impl RuleToReflect {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its rule reflected (`ParticleRule::reflect`): slow, so never on the UI thread.
    pub fn reflect(&self) -> Result<Arc<ParticleRule>> {
        (ParticleRule::reflect(self.declaration.clone()))
            .map(Arc::new)
            .map_err(|error| does_not_load(&self.name, error))
    }
}

/// Whether a reflection landing was still what its rule is.
pub enum ReflectionLanded {
    /// The rule holds it, and its UiNodes read their pins anew.
    Current,
    /// What it was reflected from is no longer what the rule is: dropped.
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
                .and_then(|rule| rule.declaration.as_deref().ok());
            // A rule's scene interface, as a library entry's: a particle scene's tabs come from
            // what it declares.
            let spots = (self.entries.scenes.interface(id))
                .map(|interface| entry_spots(rule, interface, &scene.metadata))
                .unwrap_or_default();
            self.entries.spots.insert(id, spots);
        }
    }
}

impl Document {
    /// The rules whose reflection is wanted since the last call, for tasks to run, each landing
    /// with [`Self::land_rule_reflection`].
    pub fn take_rules_to_reflect(&mut self) -> Vec<RuleToReflect> {
        std::mem::take(&mut self.entries.to_reflect)
            .into_values()
            .collect()
    }

    /// Lands `reflection`, of the rule `id` as it was when `source_hash` hashed it - dropped when
    /// the rule changed since - then the UiNodes placing it read their pins anew. It settles no
    /// particle conflict: those are read from what the rule declares, settled when it changed.
    pub fn land_rule_reflection(
        &mut self,
        id: RuleId,
        source_hash: u64,
        reflection: Result<Arc<ParticleRule>>,
    ) -> Result<ReflectionLanded> {
        if !self.entries.land_reflection(id, source_hash, reflection) {
            return Ok(ReflectionLanded::Stale);
        }
        self.revision += 1;
        self.refresh_ui_nodes_placing_rule(id)?;
        Ok(ReflectionLanded::Current)
    }

    /// The UiNodes placing the rule `id` read their pins anew, and the scenes holding them are
    /// derived again.
    fn refresh_ui_nodes_placing_rule(&mut self, id: RuleId) -> Result<()> {
        let placing = BTreeSet::from([id.entry()]);
        let authored: Vec<SceneId> = self.authored_scenes().map(|(scene, ..)| scene).collect();
        let mut holding = BTreeSet::new();
        for scene in authored {
            if self.refresh_ui_nodes_of(scene, &placing)? {
                holding.insert(scene);
            }
        }
        self.refresh_authored_scenes(Some(&holding))?;
        self.refresh_spots(Some(&holding));
        Ok(())
    }

    /// Whether compiling the authored scene `scene` waits for a rule to be reflected: one it
    /// places is pending, directly or through the scenes it places.
    pub fn waits_for_rules(&self, scene: SceneId) -> bool {
        let is_pending = |rule: RuleId| {
            (self.entries.rules.get(&rule)).is_some_and(|rule| rule.reflection.is_pending())
        };
        // Cheap exit: usually no rule is pending.
        if !self.entries.rules.keys().any(|rule| is_pending(*rule)) {
            return false;
        }
        self.places_rule(scene, is_pending)
    }

    /// Whether the authored scene `scene` places a rule `is_wanted` says, directly or through the
    /// scenes it places.
    pub fn places_rule(&self, scene: SceneId, is_wanted: impl Fn(RuleId) -> bool) -> bool {
        let mut visited = BTreeSet::new();
        let mut to_visit = vec![scene];
        while let Some(scene) = to_visit.pop() {
            if !visited.insert(scene) {
                continue;
            }
            for (_, node) in self.scene_graph(scene).into_iter().flat_map(|graph| graph.nodes()) {
                if node.payload.kind().rule().is_some_and(&is_wanted) {
                    return true;
                }
                to_visit.extend(node.payload.scenes());
            }
        }
        false
    }

    /// Reflects every rule whose reflection is wanted on this thread, landing each as its task
    /// would: for a test of the document, which has no tasks.
    #[cfg(any(test, feature = "test-support"))]
    pub fn reflect_wanted_rules_on_this_thread(&mut self) -> Result<()> {
        for to_reflect in self.take_rules_to_reflect() {
            let reflection = to_reflect.reflect();
            let landed =
                self.land_rule_reflection(to_reflect.id, to_reflect.source_hash, reflection)?;
            if let ReflectionLanded::Stale = landed {
                return Err(internal_error!(
                    "the reflection of the rule '{}' is stale as soon as it is made",
                    to_reflect.name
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

    /// The rules `ids`, as a particle scene places them: a pending one with its last reflection,
    /// which no compile reads (`Document::waits_for_rules`).
    pub fn particle_rules(&self, ids: impl IntoIterator<Item = RuleId>) -> ParticleRules {
        (ids.into_iter())
            .filter_map(|id| Some((id, self.rules.get(&id)?.held())))
            .collect()
    }

    /// Lands `reflection`, of the rule `id` as it was when `source_hash` hashed it: kept among the
    /// recent ones in any case, held by the rule only when it is still what the rule is. Returns
    /// whether it was.
    fn land_reflection(
        &mut self,
        id: RuleId,
        source_hash: u64,
        reflection: Result<Arc<ParticleRule>>,
    ) -> bool {
        self.reflections.insert(source_hash, reflection.clone());
        let Some(rule) = self.rules.get_mut(&id) else {
            return false;
        };
        if rule.source_hash != source_hash || !rule.reflection.is_pending() {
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
    pub fn particle_role(&self, kind: &UiNodeKind) -> ParticleRole<&ParticleScene> {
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
        let derived_scene = derive_scene(
            (id, &entry.name),
            scene,
            (dependencies, &modules),
            assets,
            source_hash,
        );
        derived.scenes.insert_keeping_compiles(derived_scene);
        changed.insert(id);
    }
    changed
}

/// Marks the rule pending, keeping its last reflection, and queues it for a task; removes it for a
/// scene that is no rule-playing Brick.
///
/// The rule is `id` of `scene`, named `name`, its imports resolved through `modules`, reflected
/// from what `source_hash` hashes. Its declaration is read at once, cheap; its reflection lands at
/// once too when one of what `source_hash` hashes is among the recent ones, and so does a
/// declaration that does not load. A Brick whose blocks do not parse is no rule: its scene says why.
fn want_rule_reflected<Location>(
    derived: &mut DerivedEntries,
    (id, name, source_hash): (RuleId, &str, u64),
    scene: &SceneCopySource<Location>,
    modules: impl FnOnce() -> SharedModuleResolver,
) {
    let parsed = match scene {
        SceneCopySource::Brick(brick) => brick.parse().ok().filter(ParsedBrick::is_rule),
        SceneCopySource::Isf(_)
        | SceneCopySource::Image(_)
        | SceneCopySource::Table(_)
        | SceneCopySource::BuiltIn(_) => None,
    };
    derived.to_reflect.remove(&id);
    let last = (derived.rules.remove(&id)).and_then(|rule| rule.reflection.into_known());
    let Some(parsed) = parsed else {
        return;
    };
    let declaration = (parsed.declare_rule(&modules()))
        .map(Arc::new)
        .map_err(|error| does_not_load(name, error));
    let reflection = match (&declaration, derived.reflections.get(source_hash)) {
        (Err(error), _) => RuleReflection::Done(Err(error.clone())),
        (Ok(_), Some(reflection)) => RuleReflection::Done(reflection.clone()),
        (Ok(declaration), None) => {
            let to_reflect = RuleToReflect {
                id,
                name: name.to_owned(),
                source_hash,
                declaration: declaration.clone(),
            };
            derived.to_reflect.insert(id, to_reflect);
            RuleReflection::Pending { last }
        }
    };
    let derived_rule = DerivedRule {
        name: name.to_owned(),
        declaration,
        reflection,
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
    }
    let gone_rules: Vec<RuleId> = (derived.rules.keys().copied())
        .filter(|id| !is_rule(id.entry()))
        .collect();
    for id in &gone_rules {
        derived.rules.remove(id);
        derived.to_reflect.remove(id);
    }
    (gone_scenes.into_iter())
        .chain(gone_rules.iter().map(|id| id.entry()))
        .collect()
}

/// Every entry read from a file, built in or an authored table `loro`
/// holds, derived, its rules declared and pending, for tasks to reflect. The
/// authored scenes are derived by the projection, from their graphs: cheap,
/// their compile left for later.
pub fn derive_entries(loro: &loro::LoroDoc) -> Result<DerivedEntries> {
    let scenes = super::store::scenes(loro)?;
    let assets = super::store::assets(loro)?;
    let mut derived = DerivedEntries::default();
    refresh_derived_entries(&mut derived, &scenes, &assets);
    Ok(derived)
}

/// Which authored scenes the UiNodes of each authored scene run, by the scene
/// holding them.
pub(crate) type Placements = BTreeMap<SceneId, Vec<SceneId>>;

impl Document {
    /// Brings the `Scene` of each authored scene in line with what it
    /// holds, the scenes it places first: one whose UiNodes or wires
    /// changed - those of `touched`, or every one for `None` - or that
    /// places one derived again here, is derived again when what it is
    /// derived from moved, and the UiNodes placing it read their pins anew.
    /// A graph placing itself, directly or through others, does not load,
    /// naming the cycle: two peers' edits can merge into one, which neither
    /// edit could make (`Edit::AddNode`).
    pub(super) fn refresh_authored_scenes(
        &mut self,
        touched: Option<&BTreeSet<SceneId>>,
    ) -> Result<()> {
        if touched.is_some_and(BTreeSet::is_empty) {
            return Ok(());
        }
        let placements = self.placements();
        let (order, cycle_at) = utils::producers_first(placements.keys().copied(), |id| {
            placements.get(&id).cloned().unwrap_or_default()
        });
        // Each scene in a cycle, and the cycle it is in.
        let cycles: BTreeMap<SceneId, Vec<SceneId>> = match cycle_at {
            Some(_) => placements
                .keys()
                .filter_map(|&id| Some((id, placement_path(&placements, id, id)?)))
                .collect(),
            None => BTreeMap::new(),
        };
        let mut derived_again = BTreeSet::new();
        for id in order {
            let refreshed = self.refresh_ui_nodes_of(id, &derived_again)?;
            let cycle = cycles.get(&id);
            // One in a cycle, though untouched, may have been derived before
            // the cycle was made: whichever of its scenes the walk meets
            // first, each does not load.
            let may_have_changed = touched.is_none_or(|touched| touched.contains(&id))
                || refreshed
                || self.entries.scenes.get(id).is_err()
                || cycle.is_some();
            if !may_have_changed {
                continue;
            }
            if let Some((derived, particles)) = self.derive_authored_scene_again(id, cycle)? {
                self.entries.scenes.insert_keeping_compiles(derived);
                match particles {
                    Some(particles) => self.entries.particle_scenes.insert(id, particles),
                    None => self.entries.particle_scenes.remove(&id),
                };
                derived_again.insert(id);
            }
        }
        // In a cycle, the scenes have no order: one placing another derived
        // after it reads its pins anew now. Its own scene does not load
        // whatever its pins, so it needs no deriving again.
        for &id in cycles.keys() {
            self.refresh_ui_nodes_of(id, &derived_again)?;
        }
        Ok(())
    }

    /// The UiNodes of the authored scene `graph` running one of `placing`,
    /// their pins read anew, and then its wires and bindings. Returns whether
    /// it had one.
    fn refresh_ui_nodes_of(&mut self, graph: SceneId, placing: &BTreeSet<SceneId>) -> Result<bool> {
        if placing.is_empty() {
            return Ok(false);
        }
        let shaped: BTreeSet<NodeId> = match self
            .scenes
            .get(&graph)
            .and_then(|scene| scene.graph_source())
        {
            Some(source) => (source.graph.nodes())
                .filter(|(_, node)| {
                    (self.entries_shaping_pins_of(&node.payload).iter())
                        .any(|entry| placing.contains(entry))
                })
                .map(|(id, _)| id)
                .collect(),
            None => BTreeSet::new(),
        };
        let entries = &self.entries;
        let (placed_in, source) = match self.scenes.get_mut(&graph).map(|scene| &mut scene.source) {
            Some(EntrySource::Graph(source)) => (AuthoredSceneSpec::Graph, source),
            Some(EntrySource::Particles {
                graph: source,
                settings,
            }) => (AuthoredSceneSpec::Particles(*settings), source),
            Some(EntrySource::Copy(_) | EntrySource::AuthoredTable(_)) | None => {
                return Err(internal_error!("scene {graph} is not a graph"));
            }
        };
        let mut refreshed = false;
        for (node_id, node) in source.graph.nodes_mut() {
            if shaped.contains(&node_id) {
                node.payload
                    .refresh_from_entries(entries, node_id, placed_in);
                refreshed = true;
            }
        }
        if refreshed {
            source.project_wires_and_bindings()?;
        }
        Ok(refreshed)
    }

    /// The authored scenes the UiNodes of each authored scene run, read once for
    /// a walk across them.
    pub(crate) fn placements(&self) -> Placements {
        self.authored_scenes()
            .map(|(id, _, source)| {
                let placed: BTreeSet<SceneId> = source
                    .graph()
                    .nodes()
                    .flat_map(|(_, node)| node.payload.scenes())
                    .filter(|scene| self.scene_graph(*scene).is_some())
                    .collect();
                (id, placed.into_iter().collect())
            })
            .collect()
    }

    /// The `Scene` of the authored scene `id`, against the entries as
    /// they are derived now: what a UiNode placing it calls, unloadable when
    /// it is in `cycle` ([`placement_path`] from it back to it). `None` when
    /// the one held is derived from the same: its source hash covers its
    /// kind, its graph and what each entry it places is derived from, so it
    /// is derived again when one of those is. Its compile hash leaves out
    /// what only its interface reads (`UiGraph::interface_only_hash`: its
    /// editing specs, its Inputs' defaults), so editing one compiles
    /// nothing again (`Scenes::insert_keeping_compiles`).
    fn derive_authored_scene_again(
        &self,
        id: SceneId,
        cycle: Option<&Vec<SceneId>>,
    ) -> Result<Option<(Scene, Option<Arc<ParticleScene>>)>> {
        let entry = self
            .scene(id)
            .with_internal_context(|| format!("deriving scene {id}, which is not there"))?;
        let name = entry.name().to_owned();
        let is_known = |source_hash: u64| {
            (self.entries.scenes.get(id)).is_ok_and(|known| known.source_hash() == source_hash)
        };
        if let Some(cycle) = cycle {
            let source_hash = session_hash_with(|hasher| (&name, cycle).hash(hasher));
            if is_known(source_hash) {
                return Ok(None);
            }
            let error = self.cycle_error(id, cycle);
            let unloadable = Scene::unloadable(id, name, source_hash, error);
            return Ok(Some((unloadable, None)));
        }
        let ui_graph = self.to_ui_graph(id)?;
        // What they depend on too - the default functions their unwired inputs may place: a copy
        // of one derived again derives it again.
        let runs: BTreeSet<SceneId> =
            self.with_dependencies((ui_graph.nodes.iter()).flat_map(|node| node.kind.scenes()));
        // The rules its UiNodes place too: a changed rule derives it again.
        let places: BTreeSet<RuleId> = (ui_graph.nodes.iter())
            .filter_map(|node| node.kind.rule())
            .collect();
        let hash_of_runs = |hash_of: fn(&Scene) -> u64| {
            session_hash_with(|hasher| {
                for scene in &runs {
                    (scene, self.entries.scenes.get(*scene).ok().map(hash_of)).hash(hasher);
                }
                for rule in &places {
                    // Reflected again with the scene of its entry, landing later.
                    let reflected = (self.entries.rules.get(rule))
                        .map(|derived| (derived.source_hash, derived.reflection.is_pending()));
                    (rule, reflected).hash(hasher);
                }
            })
        };
        let compile_hash = session_hash_with(|hasher| {
            (&name, entry.authored_spec()).hash(hasher);
            ui_graph.compile_hash().hash(hasher);
            hash_of_runs(Scene::compile_hash).hash(hasher);
        });
        let source_hash = session_hash_with(|hasher| {
            (compile_hash, ui_graph.interface_only_hash()).hash(hasher);
            hash_of_runs(Scene::source_hash).hash(hasher);
        });
        if is_known(source_hash) {
            return Ok(None);
        }
        let hashes = SceneHashes {
            source: source_hash,
            compile: compile_hash,
        };
        let scenes = self.entries.scenes.subset(runs.iter().copied());
        Ok(Some(match &entry.source {
            EntrySource::Graph(_) => {
                let source = GraphScene::new(ui_graph, scenes);
                (Scene::from_source(id, name, hashes, source), None)
            }
            EntrySource::Particles { settings, .. } => {
                let rules = self.entries.particle_rules(places);
                let packs = self.entries.particle_scenes_among(runs);
                let source = Arc::new(ParticleScene::new(
                    ui_graph, *settings, scenes, rules, packs,
                ));
                let scene = Scene::from_shared_source(id, name, hashes, source.clone());
                (scene, Some(source))
            }
            EntrySource::Copy(_) | EntrySource::AuthoredTable(_) => {
                return Err(internal_error!(
                    "deriving scene {id} as an authored scene, which it is not"
                ));
            }
        }))
    }

    /// Why the authored scene `id`, in `cycle` ([`placement_path`] from `id`
    /// back to it), does not load.
    fn cycle_error(&self, id: SceneId, cycle: &[SceneId]) -> Error {
        user_error!(
            "the scene {} places itself{}",
            self.quoted_name(id),
            self.through_clause(cycle)
        )
        .fix("remove one of the nodes placing a scene of the cycle")
    }

    /// Errs, as the user's, when a UiNode of the authored scene `scene` running
    /// `runs` would place `scene` itself, directly or through other graph
    /// scenes: no scene can run inside itself.
    pub(super) fn verify_places_no_cycle(&self, scene: SceneId, runs: &[SceneId]) -> Result<()> {
        self.verify_places_no_cycle_in(&self.placements(), scene, runs)
    }

    /// [`Self::verify_places_no_cycle`] with the project's `placements`.
    pub(super) fn verify_places_no_cycle_in(
        &self,
        placements: &Placements,
        scene: SceneId,
        runs: &[SceneId],
    ) -> Result<()> {
        for &placed in runs {
            if placed == scene {
                return Err(user_error!(
                    "the scene {} cannot place itself",
                    self.quoted_name(scene)
                )
                .fix("place another scene"));
            }
            let Some(path) = placement_path(placements, placed, scene) else {
                continue;
            };
            return Err(user_error!(
                "{} cannot be placed in {}, which it places{}",
                self.quoted_name(placed),
                self.quoted_name(scene),
                self.through_clause(&path),
            )
            .fix("place another scene"));
        }
        Ok(())
    }

    /// ", through 'A', then 'B'": the scenes `path` passes through between
    /// its first and its last; nothing when it passes through none.
    fn through_clause(&self, path: &[SceneId]) -> String {
        let through: Vec<String> = path
            .get(1..path.len().saturating_sub(1))
            .unwrap_or_default()
            .iter()
            .map(|scene| self.quoted_name(*scene))
            .collect();
        if through.is_empty() {
            String::new()
        } else {
            format!(", through {}", through.join(", then "))
        }
    }

    /// The name of the scene `id`, quoted: `'Blur'`.
    fn quoted_name(&self, id: SceneId) -> String {
        self.scene(id)
            .map_or_else(|| "?".to_owned(), |scene| format!("'{}'", scene.name()))
    }
}

/// The shortest chain of authored scenes from `from` to `to`, each placing the
/// next, both included - `[id, .., id]` for a cycle through `id`; `None`
/// when `from` places `to` through none.
pub(super) fn placement_path(
    placements: &Placements,
    from: SceneId,
    to: SceneId,
) -> Option<Vec<SceneId>> {
    utils::shortest_path(from, to, |scene| {
        placements.get(&scene).cloned().unwrap_or_default()
    })
}

/// The id the tables store knows the authored table `scene` by.
pub fn table_id(scene: SceneId) -> TableId {
    TableId::from_raw(scene.raw())
}

#[cfg(test)]
mod tests {
    use super::super::{Dependencies, Document, Edit, PortableScene, SceneId, new_scene_id};
    use coollab_formats::BuiltInSource;
    use coollab_scenes::{CopySource, SceneCopySource};
    use scene_format::EntryMetadata;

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
        assert!(scene.interface().is_err());
        assert!(document.interface(id).is_none());
    }

    /// A rule's reflection runs on a task, landing later: one landing after a newer edit of the
    /// rule is dropped, the rule staying pending until the newer one lands.
    #[test]
    fn a_reflection_landing_after_a_newer_edit_is_dropped() {
        use super::super::test_support::{SPRAY_POSITIONED, SPRAY_SIZED, copy, library, rule_entry};
        use super::{ReflectionLanded, RuleReflection};
        use coollab_formats::RuleId;
        use crate::document::NewVersion;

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
            let mut wanted = document.take_rules_to_reflect();
            assert_eq!(wanted.len(), 1);
            wanted.remove(0)
        };
        let first = edit_to(&mut document, SPRAY_SIZED);
        let second = edit_to(&mut document, SPRAY_POSITIONED);
        fn reflection(document: &Document, spray: SceneId) -> &RuleReflection {
            &document.entries().rules[&RuleId::of_entry(spray)].reflection
        }

        let landed = document
            .land_rule_reflection(first.id, first.source_hash, first.reflect())
            .unwrap();
        assert!(matches!(landed, ReflectionLanded::Stale));
        assert!(reflection(&document, spray).is_pending());

        let landed = document
            .land_rule_reflection(second.id, second.source_hash, second.reflect())
            .unwrap();
        assert!(matches!(landed, ReflectionLanded::Current));
        let RuleReflection::Done(Ok(rule)) = reflection(&document, spray) else {
            panic!("the second edit's reflection landed");
        };
        let inputs: Vec<&str> = (rule.interface().inputs.iter())
            .map(|input| input.contract.id.as_str())
            .collect();
        assert!(!inputs.contains(&"size"), "the first edit's input: {inputs:?}");
    }

    /// Graph scenes: placed in another graph by their Input and Output
    /// UiNodes, never in themselves.
    mod graph_scenes {
        use crate::document::test_support::*;
        use crate::document::*;
        use coollab_formats::ui_graph::{UiNodeIndex, build_preview_graph};
        use coollab_formats::{GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration};
        use egui::Pos2;
        use egui_noodle::{InPin, OutPin, Wire};
        use scene_format::EntryMetadata;
        use shader_utils::NAGA_STACK_SIZE;
        use slots::prelude::{NumberValue, Value};
        use slots::{EditingSpec, SlotId, SlotType, ValueType};
        use tasks::{Config, Tasks};

        fn new_graph(document: &mut Document, name: &str) -> SceneId {
            let id = new_scene_id().unwrap();
            Edit::AddScene {
                id,
                name: name.to_owned(),
                spec: AuthoredSceneSpec::Graph,
                metadata: EntryMetadata::default(),
            }
            .apply(document)
            .unwrap();
            id
        }

        fn add(
            document: &mut Document,
            minter: &mut NodeIdMinter,
            scene: SceneId,
            kind: UiNodeKind,
        ) -> NodeId {
            let id = minter.mint();
            Edit::AddNode {
                id,
                scene,
                kind,
                pos: Pos2::ZERO,
            }
            .apply(document)
            .unwrap();
            id
        }

        fn image_input_kind(label: &str) -> UiNodeKind {
            UiNodeKind::Input(InputDeclaration {
                id: SlotId::new(label).unwrap(),
                label: label.to_owned(),
                slot_type: SlotType::RADIANCE_IMAGE,
                editing_spec: EditingSpec::default(),
                archetype_part: None,
            })
        }

        fn image_output_kind(label: &str) -> UiNodeKind {
            UiNodeKind::Output(OutputDeclaration {
                id: SlotId::new(label).unwrap(),
                label: label.to_owned(),
                slot_type: SlotType::RADIANCE_IMAGE,
                archetype_part: None,
            })
        }

        /// The one pin of an Input UiNode, its output.
        fn pin_of_input_node(node: NodeId) -> OutPin<NodeId> {
            OutPin {
                node,
                output: output_id(GRAPH_UI_NODE_PIN),
            }
        }

        /// The one pin of an Output UiNode, its input.
        fn pin_of_output_node(node: NodeId) -> InPin<NodeId> {
            InPin {
                node,
                input: input_id(GRAPH_UI_NODE_PIN),
            }
        }

        /// A graph scene taking an image `source`, which it gives on as
        /// `image` through `post.fs`; and its Input UiNode.
        fn post_scene(document: &mut Document, minter: &mut NodeIdMinter) -> (SceneId, NodeId) {
            let scene = new_graph(document, "Post scene");
            let source = add(document, minter, scene, image_input_kind("source"));
            let post_fs = scene_kind(document, "post.fs");
            let post = add(document, minter, scene, post_fs);
            let output = add(document, minter, scene, image_output_kind("image"));
            add_wire(
                document,
                Wire {
                    from: pin_of_input_node(source),
                    to: input(post, "input_image"),
                },
            );
            add_wire(
                document,
                Wire {
                    from: image_output(post),
                    to: pin_of_output_node(output),
                },
            );
            (scene, source)
        }

        /// What the preview of `node` compiles to, built against the
        /// document's scenes.
        fn compile_preview(document: &Document, node: NodeId) -> utils::Result<()> {
            let ui_graph = document.to_ui_graph(document.scene_of(node).unwrap())?;
            let previewed = UiNodeIndex(
                ui_graph
                    .nodes
                    .iter()
                    .position(|placed| placed.id == node)
                    .unwrap(),
            );
            let (graph, _) =
                build_preview_graph(&ui_graph, previewed, document.compilable_scenes())?;
            let tasks = Tasks::new(Config {
                worker_stack_size: Some(NAGA_STACK_SIZE),
                ..Config::default()
            })?;
            let compiled = tasks.run_and_wait("compile", |task| async move {
                compiler::compile_root(Box::new(graph), &task).await
            });
            tasks.shutdown();
            compiled.map(|_| ())
        }

        /// Placed in another graph, a graph scene's UiNode draws its Input
        /// and Output UiNodes as pins, and the graph placing it compiles.
        #[test]
        fn a_graph_scene_placed_in_another_draws_its_inputs_and_outputs() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let parent = scene(&mut document);
            let (child, _) = post_scene(&mut document, &mut minter);
            let generator = place(&mut document, &mut minter, "generator.fs");
            let placed = add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(PlacedScene::new(child)),
            );
            add_wire(&mut document, wire(generator, placed, "source"));

            let payload = &document.node(placed).unwrap().payload;
            let inputs: Vec<&str> = payload
                .scene_inputs()
                .map(|slot| slot.contract.id.as_str())
                .collect();
            assert_eq!(inputs, ["source"]);
            assert!(
                payload
                    .interface()
                    .is_some_and(|interface| !interface.outputs.is_empty())
            );
            assert_eq!(document.graph_of(placed).unwrap().wires().len(), 1);
            compile_preview(&document, placed).unwrap();
        }

        /// An input relabelled keeps its id: the wire into it in a graph
        /// placing its scene holds.
        #[test]
        fn a_relabelled_input_keeps_the_wires_into_it() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let parent = scene(&mut document);
            let (child, input) = post_scene(&mut document, &mut minter);
            let generator = place(&mut document, &mut minter, "generator.fs");
            let placed = add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(PlacedScene::new(child)),
            );
            add_wire(&mut document, wire(generator, placed, "source"));

            let UiNodeKind::Input(mut declaration) =
                document.node(input).unwrap().payload.kind().clone()
            else {
                panic!("the input is an Input UiNode");
            };
            declaration.label = "Picture".to_owned();
            Edit::SetKind {
                id: input,
                kind: UiNodeKind::Input(declaration),
            }
            .apply(&mut document)
            .unwrap();

            let payload = &document.node(placed).unwrap().payload;
            let labels: Vec<String> = (payload.scene_inputs())
                .map(|slot| slot.label().into_owned())
                .collect();
            assert_eq!(labels, ["Picture"]);
            assert_eq!(document.graph_of(placed).unwrap().wires().len(), 1);
        }

        /// No scene runs inside itself: placing it in itself, or in a scene
        /// it places, is refused, naming the scenes.
        #[test]
        fn a_scene_placing_itself_is_refused() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let parent = scene(&mut document);
            let (child, _) = post_scene(&mut document, &mut minter);
            let in_itself = Edit::AddNode {
                id: minter.mint(),
                scene: child,
                kind: UiNodeKind::Scene(PlacedScene::new(child)),
                pos: Pos2::ZERO,
            }
            .apply(&mut document);
            assert_eq!(in_itself.unwrap_err().kind(), utils::ErrorKind::User);

            add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(PlacedScene::new(child)),
            );
            let through_its_child = Edit::AddNode {
                id: minter.mint(),
                scene: child,
                kind: UiNodeKind::Scene(PlacedScene::new(parent)),
                pos: Pos2::ZERO,
            }
            .apply(&mut document);
            let error = through_its_child.unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User);
            let placements = document.placements();
            let refused = document.verify_may_place(
                child,
                &UiNodeKind::Scene(PlacedScene::new(parent)),
                &placements,
            );
            assert!(refused.is_err());
        }

        /// Two peers each placing one scene in the other merge into a
        /// cycle neither edit could make: neither scene loads, each saying
        /// why.
        #[test]
        fn a_cycle_merged_from_two_peers_does_not_load() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let first = scene(&mut document);
            let (second, _) = post_scene(&mut document, &mut minter);
            let mut peer = Document::new();
            peer.import(&[document.export()]).unwrap();

            add(
                &mut document,
                &mut minter,
                first,
                UiNodeKind::Scene(PlacedScene::new(second)),
            );
            add(
                &mut peer,
                &mut minter,
                second,
                UiNodeKind::Scene(PlacedScene::new(first)),
            );
            document.import(&[peer.export()]).unwrap();

            for id in [first, second] {
                let error = document
                    .compilable_scenes()
                    .get(id)
                    .unwrap()
                    .interface()
                    .unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::User);
                assert!(document.interface(id).is_none());
            }
        }

        /// Two peers editing two fields of one Input UiNode both keep
        /// theirs: what it is is stored field by field.
        #[test]
        fn two_peers_editing_two_fields_of_a_ui_node_both_keep_theirs() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let scene = scene(&mut document);
            let declaration = InputDeclaration {
                id: SlotId::new("speed").unwrap(),
                label: "speed".to_owned(),
                slot_type: SlotType::single(ValueType::Number),
                editing_spec: EditingSpec::default(),
                archetype_part: None,
            };
            let input = add(
                &mut document,
                &mut minter,
                scene,
                UiNodeKind::Input(declaration.clone()),
            );
            let mut peer = Document::new();
            peer.import(&[document.export()]).unwrap();

            let relabelled = InputDeclaration {
                label: "Speed".to_owned(),
                ..declaration.clone()
            };
            Edit::SetKind {
                id: input,
                kind: UiNodeKind::Input(relabelled),
            }
            .apply(&mut document)
            .unwrap();
            let ranged = InputDeclaration {
                editing_spec: EditingSpec::of_soft_range(0.0, 2.0),
                ..declaration
            };
            Edit::SetKind {
                id: input,
                kind: UiNodeKind::Input(ranged),
            }
            .apply(&mut peer)
            .unwrap();
            document.import(&[peer.export()]).unwrap();

            let UiNodeKind::Input(merged) = document.node(input).unwrap().payload.kind() else {
                panic!("the UiNode is an Input");
            };
            assert_eq!(merged.label, "Speed");
            assert_eq!(merged.editing_spec, EditingSpec::of_soft_range(0.0, 2.0));
        }

        fn number(value: f64) -> Value {
            Value::Number(NumberValue(value))
        }

        /// Placing a graph scene copies the default set on each of its
        /// Inputs onto the UiNode placing it, which then keeps it: a later
        /// change of the default leaves the scenes placed as they were.
        #[test]
        fn placing_a_graph_scene_copies_its_inputs_defaults() {
            let (mut document, mut minter) = (Document::new(), NodeIdMinter::new().unwrap());
            let parent = scene(&mut document);
            let child = new_graph(&mut document, "Child");
            let speed = add(
                &mut document,
                &mut minter,
                child,
                UiNodeKind::Input(InputDeclaration {
                    id: SlotId::new("speed").unwrap(),
                    label: "speed".to_owned(),
                    slot_type: SlotType::single(ValueType::Number),
                    editing_spec: EditingSpec::default(),
                    archetype_part: None,
                }),
            );
            let set_default = |document: &mut Document, value: f64| {
                Edit::SetPinValue {
                    id: speed,
                    input: own_value_input(),
                    value: Some(number(value)),
                }
                .apply(document)
                .unwrap();
            };
            set_default(&mut document, 2.0);
            let placed = add(
                &mut document,
                &mut minter,
                parent,
                UiNodeKind::Scene(PlacedScene::new(child)),
            );
            let value_on_placed = |document: &Document| {
                document
                    .node(placed)
                    .unwrap()
                    .payload
                    .pin_value(input_id("speed"))
                    .cloned()
            };
            assert_eq!(value_on_placed(&document), Some(number(2.0)));

            set_default(&mut document, 5.0);
            assert_eq!(value_on_placed(&document), Some(number(2.0)));
        }
    }
}
