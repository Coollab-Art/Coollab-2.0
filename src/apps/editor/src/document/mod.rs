//! The document the user authors: its scenes - node graphs, and the scenes
//! read from files their UiNodes run - and their translation into the
//! UI-agnostic `UiGraph` that `coollab-formats` compiles. View state - pan,
//! zoom, selection, what the preview shows - lives in `node_graph`, not here.
//!
//! The graph is private: the only way to change it is an [`Edit`], applied
//! by a command. That is what makes undo, scripting and remote control
//! complete - nothing can slip past them. See the golden rule in
//! `guidelines/editor.md`.

mod asset;
mod audio;
mod authored_scenes;
mod compilable;
mod conflicts;
mod controller_mappings;
mod copy;
mod dependencies;
mod derived;
mod edit;
mod events;
mod holder;
use holder::ScenesOfHolders;
mod node;
mod node_id;
mod owned;
mod particles;
mod person;
mod plugging;
mod projection;
mod scene;
mod scene_file;
mod store;
mod switcher;
mod table_at;
#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "`TestEditor` takes a part; the rest serves the unit tests"
    )
)]
#[expect(clippy::unwrap_used, reason = "test code, which may panic")]
pub(crate) mod test_support;
mod translation;

pub use asset::{ASSETS_FOLDER, Asset, AssetFile};
pub use audio::{AudioEnding, AudioSource};
pub(crate) use authored_scenes::Placements;
pub use compilable::{
    DerivedEntries, Landed, RuleToReflect, SceneToDerive, ToLand, derive_entries, table_id,
};
pub use conflicts::{
    CellConflict, CellSettlement, Conflict, Field, FieldConflict, OrphanConflict, OrphanSettlement,
};
pub(crate) use controller_mappings::mappable_value_type;
pub use controller_mappings::{
    ControllerMapping, MappingId, PreviewEvent, PreviewValue, ValueAddress, is_mappable,
};
pub use coollab_formats::ui_graph::{HeldBy, WireInto};
pub use copy::AssetPlan;
pub use dependencies::Dependencies;
pub use derived::{Derived, InputValues, PlacementView, ProjectedNode};
pub use edit::Edit;
pub use holder::HolderId;
pub use node::*;
pub use node_id::{AssetId, AuthoredIdMinter, NodeId, SceneId, new_scene_id};
pub use owned::{FunctionInput, TakesAFunction, nesting_edit, owned_node_id};
pub(crate) use particles::TranslatedParticleScene;
pub use particles::{ParticleChanges, PlacingRule, imagined_node};
pub use person::{Person, session_name};
pub use plugging::{ProjectedPlug, WirePlug};
pub use scene::*;
pub use scene_file::*;
pub use switcher::{GridCell, ProjectedClip, SwitcherSource};
pub use table_at::{TableAt, TableAtRef};

use control::{ControlChangeId, Reading};
use coollab_formats::ui_graph::MIN_RATE_INPUT;
use coollab_formats::{
    AuthoredSceneKind, EntryToPlace, HoldsPlaced, PlacementTarget, UiNodeKindOf,
    rule_placed_as_a_scene_error,
};
#[cfg(test)]
use coollab_scenes::{CopySource, SceneCopySource};
use egui_noodle::{Graph, InputId, Node};
use events::ChangeEvents;
use loro::{ExportMode, Frontiers, IdSpan, LoroDoc};
use runtime::{PlaybackSpeed, TableId, ValueKey};
use scene_format::{InterfaceState, Scenes};
use slots::prelude::Value;
use slots::{InputSlot, Interface, SlotId, SlotPath};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use table::AuthoredTable;
use utils::{
    Error, OptionExt, Result, ResultExt, first_unused, internal_error, order_after_last,
    sorted_by_order, user_error,
};

/// What a commit under an origin starting with this is: off the undo
/// history, which excludes it (`command::History`).
pub const NOT_UNDOABLE: &str = "not-undoable";
const UNRECORDED: &str = "not-undoable:unrecorded";

/// The truth is a Loro document (`store`), which merges with other peers'
/// and which undo walks back; each scene is what it projects to, a graph in
/// the form the canvas draws and compilation reads, with each UiNode's pins.
pub struct Document {
    loro: LoroDoc,
    scenes: BTreeMap<SceneId, EntryInProject>,
    /// The scene each UiNode, placement and layer is in.
    scene_of: ScenesOfHolders,
    /// Each UiNode as it was last projected, to project only what changed.
    projected: BTreeMap<NodeId, serde_json::Value>,
    /// What the UiNodes placing each entry call or place - derived, never
    /// stored: when its entry or one of its assets changes, or off the UI
    /// thread when the project opens (`derive_entries`); an authored
    /// scene's, after each projection (`Self::refresh_authored_scenes`).
    entries: DerivedEntries,
    /// The files the project's scenes use.
    assets: BTreeMap<AssetId, Asset>,
    /// The `revision` each authored table last changed at: what tells what
    /// reads its cells to read them again.
    table_changed_at: BTreeMap<TableAt, u64>,
    /// Who each session that wrote to the document is, by session.
    sessions: BTreeMap<String, Person>,
    /// Who misses which linked file: the persons, by machine, by asset.
    missing: BTreeMap<AssetId, BTreeMap<String, String>>,
    /// Which control of which device drives which value.
    controller_mappings: BTreeMap<MappingId, ControllerMapping>,
    /// How each control's messages are read, once heard or picked: shared by every mapping of it.
    control_readings: BTreeMap<ControlChangeId, Reading>,
    /// How fast the preview plays the project: its own, undone and synced like an edit.
    playback_speed: PlaybackSpeed,
    /// Where the audio its scenes hear comes from: the project's, undone and synced like an edit.
    audio_source: AudioSource,
    /// Bumped by every projection but one that only moved UiNodes: what tells a
    /// cache of something derived from the document to derive it again. Where a
    /// UiNode sits means nothing, and the canvas reads it from the graph.
    revision: u64,
    /// The UiNodes whose interface was read again, or that are gone, since the last
    /// [`Self::take_interfaces_read`]: whose interface status is to show again.
    interfaces_read: BTreeSet<NodeId>,
    /// Why the defaults of each UiNode or layer could not be placed, as the last convergence
    /// found, until [`Self::take_default_failures`].
    default_failures: Option<BTreeMap<HolderId, Error>>,
    /// Run right before the next edit's commit, once: what opens the undo
    /// entry of the command being executed, only if it changes something
    /// (`History::begin_entry`).
    before_first_commit: Option<BeforeFirstCommit>,
    /// The origin the edits commit under: `None` for an undoable command's.
    edit_origin: Option<&'static str>,
    /// What each commit, import, undo and rollback touched, for the
    /// projection to follow.
    change_events: ChangeEvents,
    /// How many times a scene was translated to the form `coollab-formats` compiles
    /// (`translation.rs`, `Self::to_switcher`): what a test of what a frame costs reads.
    #[cfg(any(test, feature = "test-support"))]
    scenes_translated: std::sync::atomic::AtomicU64,
}

/// What runs right before a command's first commit.
pub(crate) type BeforeFirstCommit = Box<dyn FnOnce() -> Result<()> + Send>;

/// What uses a file of the project ([`Document::asset_users`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetUser {
    /// A copy or a table reading it.
    Scene(SceneId),
    /// The project's audio source, playing it.
    AudioSource,
}

/// What the project holds and nothing uses (`Document::unused`): what a
/// cleanup offers to remove.
pub struct Unused {
    /// The scenes the user imported that no UiNode runs.
    pub imported: Vec<SceneId>,
    /// The copies of library entries no UiNode runs.
    pub library: Vec<SceneId>,
    /// The assets no scene in use names: those of the unused scenes, and those
    /// nothing names at all.
    pub assets: Vec<AssetId>,
}

/// What a projection changed. Only what was edited itself: not the ends of a
/// wire edited, nor the UiNodes placing a scene edited.
#[derive(Default)]
pub struct Changes {
    /// Each authored scene whose UiNodes or wires were edited, with the
    /// UiNodes, placements and layers added, removed or edited in it - none when only wires were.
    pub edited: BTreeMap<SceneId, BTreeSet<HolderId>>,
    /// The authored scenes added, removed, renamed or reordered.
    pub scenes: BTreeSet<SceneId>,
}

impl Changes {
    pub(crate) fn extend(&mut self, other: Changes) {
        for (scene, nodes) in other.edited {
            self.edited.entry(scene).or_default().extend(nodes);
        }
        self.scenes.extend(other.scenes);
    }

    pub(crate) fn note_node(&mut self, scene: SceneId, node: impl Into<HolderId>) {
        self.edited.entry(scene).or_default().insert(node.into());
    }

    pub(crate) fn note_wires(&mut self, scene: SceneId) {
        self.edited.entry(scene).or_default();
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self::of(LoroDoc::new())
    }

    fn of(loro: LoroDoc) -> Self {
        let change_events = ChangeEvents::subscribe(&loro);
        Self {
            change_events,
            loro,
            scenes: BTreeMap::new(),
            scene_of: ScenesOfHolders::default(),
            projected: BTreeMap::new(),
            entries: DerivedEntries::default(),
            assets: BTreeMap::new(),
            table_changed_at: BTreeMap::new(),
            sessions: BTreeMap::new(),
            missing: BTreeMap::new(),
            controller_mappings: BTreeMap::new(),
            control_readings: BTreeMap::new(),
            playback_speed: PlaybackSpeed::REAL_TIME,
            audio_source: AudioSource::Live,
            revision: 0,
            interfaces_read: BTreeSet::new(),
            default_failures: None,
            before_first_commit: None,
            edit_origin: None,
            #[cfg(any(test, feature = "test-support"))]
            scenes_translated: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// How many times a scene was translated to the form `coollab-formats` compiles this session.
    #[cfg(any(test, feature = "test-support"))]
    pub fn scenes_translated(&self) -> u64 {
        (self.scenes_translated).load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Moves whenever what the document means might have changed: not when
    /// UiNodes only moved.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The UiNodes whose interface was read again since the last call, or that are gone: what
    /// shows each one's failure, once a frame, reads only those.
    pub fn take_interfaces_read(&mut self) -> BTreeSet<NodeId> {
        std::mem::take(&mut self.interfaces_read)
    }

    /// What the UiNodes call: their pins are read from it, and their graphs
    /// built against it.
    pub fn compilable_scenes(&self) -> &Scenes {
        &self.entries.scenes
    }

    /// What is derived of each entry: what the UiNodes call, and the
    /// particle rules reflected, which the particle scenes compile.
    pub fn entries(&self) -> &DerivedEntries {
        &self.entries
    }

    /// The pins of a UiNode placing `scene`, its last while it is pending; `None` when it is not
    /// there, or does not load.
    pub fn interface(&self, scene: SceneId) -> Option<&Interface> {
        self.entries.scenes.latest_interface(scene).map(Arc::as_ref)
    }

    /// The pins of a UiNode packing the particle scene `scene`, a rule's;
    /// `None` when it is no particle scene, or does not load.
    pub fn pack_pins(&self, scene: SceneId) -> Option<&Arc<Interface>> {
        let packed = self.entries.particle_scenes.get(&scene)?;
        packed.pack_pins().ok()
    }

    /// What the project holds and nothing uses, for a cleanup. What an entry a UiNode places
    /// depends on - a default function, a module - is used, though no UiNode shows it.
    pub fn unused(&self) -> Unused {
        let used_scenes: BTreeSet<SceneId> = self.with_dependencies(
            (self.placements_everywhere())
                .filter_map(|(_, placement)| placement.placed.placed_entry()),
        );
        let mut unused = Unused {
            imported: Vec::new(),
            library: Vec::new(),
            assets: Vec::new(),
        };
        for (id, scene) in self.copies_and_tables() {
            if used_scenes.contains(&id) {
                continue;
            }
            if scene.is_brought_in() {
                unused.imported.push(id);
            } else {
                unused.library.push(id);
            }
        }
        unused.assets = (self.assets.keys())
            .filter(|asset| {
                !self.asset_users(**asset).any(|user| match user {
                    AssetUser::Scene(scene) => used_scenes.contains(&scene),
                    AssetUser::AudioSource => true,
                })
            })
            .copied()
            .collect();
        unused
    }

    /// What uses the file of `asset`.
    pub fn asset_users(&self, asset: AssetId) -> impl Iterator<Item = AssetUser> + '_ {
        let scenes = (self.copies_and_tables())
            .filter(move |(_, scene)| scene.assets().contains(&asset))
            .map(|(id, _)| AssetUser::Scene(id));
        let audio_source =
            (self.audio_source.asset() == Some(asset)).then_some(AssetUser::AudioSource);
        scenes.chain(audio_source)
    }

    /// The files a UiNode running `scene` reads.
    pub fn assets_of(&self, scene: SceneId) -> Vec<AssetId> {
        self.scenes
            .get(&scene)
            .map(EntryInProject::assets)
            .unwrap_or_default()
    }

    pub fn assets(&self) -> &BTreeMap<AssetId, Asset> {
        &self.assets
    }

    pub fn asset(&self, id: AssetId) -> Option<&Asset> {
        self.assets.get(&id)
    }

    /// The authored tables: the scenes', and those the UiNodes hold for their unwired Table
    /// inputs, each with the id the tables store knows it by, which an executable reads it by.
    pub fn tables(&self) -> impl Iterator<Item = (TableId, &AuthoredTable, TableAtRef<'_>)> {
        let of_scenes = (self.scenes.iter()).filter_map(|(id, scene)| {
            Some((table_id(*id), scene.table()?, TableAtRef::Scene(*id)))
        });
        let of_nodes = self.node_tables().map(|(scene, node, slot, table)| {
            let id = TableId::of_unwired_input(scene, node.as_authored(), slot);
            (id, table, TableAtRef::NodeInput { node, slot })
        });
        of_scenes.chain(of_nodes)
    }

    /// The tables the placements hold for their unwired Table inputs, on a canvas or nested in an
    /// input, with the scene and the placement holding each.
    fn node_tables(&self) -> impl Iterator<Item = (SceneId, NodeId, &SlotPath, &AuthoredTable)> {
        (self.scenes.keys())
            .flat_map(|scene| {
                (self.placements_in(*scene)).map(move |(node, placed)| (*scene, node, placed))
            })
            .flat_map(|(scene, node, placed)| {
                (placed.values.values.tables.iter())
                    .map(move |(slot, table)| (scene, node, slot, table))
            })
    }

    /// Every placement of the authored scene `scene`, by its id: its UiNodes' and those nested in
    /// them, or a Switcher's clips and those nested in its clips and layers. None for any other
    /// scene.
    pub fn placements_in(&self, scene: SceneId) -> impl Iterator<Item = (NodeId, &Placement)> {
        let entry = self.scenes.get(&scene);
        let of_graph =
            (entry.and_then(|entry| entry.graph_source()).into_iter()).flat_map(|source| {
                let canvas = (source.nodes())
                    .flat_map(|(_, node)| projection::placements_of(&node.payload.node));
                let held = (source.held.values())
                    .flat_map(|held| held.placement.placements())
                    .map(|placement| (NodeId::placing(placement.id), placement));
                canvas.chain(held)
            });
        let of_switcher = (entry.and_then(|entry| entry.switcher_source()).into_iter())
            .flat_map(SwitcherSource::placements);
        of_graph.chain(of_switcher)
    }

    /// The authored table at `table`; `None` once it is not there.
    pub fn authored_table(&self, table: &TableAt) -> Option<&AuthoredTable> {
        match table {
            TableAt::Scene(scene) => self.scene(*scene)?.table(),
            TableAt::NodeInput { node, slot } => {
                (self.placement(*node)?.placement.values.values.tables).get(slot)
            }
        }
    }

    /// The scene `table` is in: a table scene, or the scene of the UiNode holding it. `None` once
    /// it is not there.
    pub fn scene_holding(&self, table: &TableAt) -> Option<SceneId> {
        match table {
            TableAt::Scene(scene) => self.scene(*scene).map(|_| *scene),
            TableAt::NodeInput { node, .. } => self.scene_of(*node),
        }
    }

    /// The [`Self::revision`] the authored table `table` last changed at - its
    /// cells or its columns: what tells whether it changed, within this
    /// session.
    pub fn table_changed_at(&self, table: &TableAt) -> Option<u64> {
        self.table_changed_at.get(table).copied()
    }

    /// Who the session `session` is, if it recorded it.
    pub fn person(&self, session: &str) -> Option<&Person> {
        self.sessions.get(session)
    }

    /// Who each session that recorded it is: a person with several sessions
    /// comes up once per session.
    pub fn session_people(&self) -> impl Iterator<Item = &Person> {
        self.sessions.values()
    }

    /// Who the session `session` is, by name: "Someone" until it recorded
    /// it.
    pub fn person_name(&self, session: &str) -> String {
        self.person(session)
            .map_or_else(|| "Someone".to_owned(), |person| person.name.clone())
    }

    /// Who this session is, once it recorded it.
    pub fn own_person(&self) -> Option<&Person> {
        self.sessions.get(&session_name(self.loro.peer_id()))
    }

    /// The name of who this session is, once it recorded it: who refreshed
    /// an asset's file.
    pub fn own_name(&self) -> Option<String> {
        self.own_person().map(|person| person.name.clone())
    }

    /// How fast the preview plays the project: real time until the user sets a speed.
    pub fn playback_speed(&self) -> PlaybackSpeed {
        self.playback_speed
    }

    /// Where the audio the project's scenes hear comes from: the live input until the user picks
    /// a file.
    pub fn audio_source(&self) -> &AudioSource {
        &self.audio_source
    }

    /// Who misses the linked file of `asset`: the persons, by machine.
    pub fn missing_for(&self, asset: AssetId) -> Option<&BTreeMap<String, String>> {
        self.missing.get(&asset)
    }

    /// Who works on the machine `machine_id`, if one of its sessions
    /// recorded it.
    pub fn person_on(&self, machine_id: &str) -> Option<&Person> {
        self.sessions
            .values()
            .find(|person| person.machine_id == machine_id)
    }

    /// The entries that are no authored scene: the copies - of a file, a
    /// built-in scene, a particle rule - and the authored tables.
    pub fn copies_and_tables(&self) -> impl Iterator<Item = (SceneId, &EntryInProject)> {
        self.scenes
            .iter()
            .filter(|(_, scene)| scene.authored_spec().is_none())
            .map(|(id, scene)| (*id, scene))
    }

    /// The entries a UiNode places as the project's own, whatever their kind
    /// ([`EntryInProject::is_placeable_from_project`]).
    pub fn placeable_project_entries(&self) -> impl Iterator<Item = (SceneId, &EntryInProject)> {
        (self.scenes.iter())
            .filter(|(_, scene)| scene.is_placeable_from_project())
            .map(|(id, scene)| (*id, scene))
    }

    /// The first of `numbered(1)`, `numbered(2)`... that names no scene of the
    /// project.
    pub fn unused_scene_name(&self, numbered: impl Fn(u32) -> String) -> String {
        first_unused(numbered, |name| {
            self.scenes.values().any(|scene| scene.name() == name)
        })
    }

    /// `name`, or `name 2`, `name 3`... when a scene of the project already
    /// has it: what a scene brought into the project is named.
    pub fn unused_copy_name(&self, name: &str) -> String {
        self.unused_copy_name_beside(name, &[])
    }

    /// [`Self::unused_copy_name`], also unlike each of `taken`: the names of the scenes one
    /// change adds together.
    pub fn unused_copy_name_beside(&self, name: &str, taken: &[String]) -> String {
        let numbered = |number| match number {
            1 => name.to_owned(),
            _ => format!("{name} {number}"),
        };
        first_unused(numbered, |candidate| {
            taken.iter().any(|taken| taken == candidate)
                || self.scenes.values().any(|scene| scene.name() == candidate)
        })
    }

    /// The UiNodes and the nested placements placing any of `scenes` - or of the rules among
    /// them.
    pub fn nodes_placing(&self, scenes: &[SceneId]) -> Vec<NodeId> {
        (self.placements_everywhere())
            .filter(|(_, placement)| {
                (placement.placed.placed_entry()).is_some_and(|scene| scenes.contains(&scene))
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// Every placement of every scene, on a canvas, in a Switcher's cell or nested in an input,
    /// by its id.
    pub fn placements_everywhere(&self) -> impl Iterator<Item = (NodeId, &Placement)> {
        (self.scenes.keys()).flat_map(|scene| self.placements_in(*scene))
    }

    /// What the UiNode or the placement `id` is, as the document stores it.
    pub fn stored_kind(&self, id: NodeId) -> Option<StoredKind> {
        match self.node(id) {
            Some(node) => Some(node.payload.node.kind().to_stored()),
            None => Some(StoredKind::Placement(
                self.placement(id)?.placement.placed.clone(),
            )),
        }
    }

    /// The authored scenes placing the entry `entry` - a scene, or a rule - directly or through
    /// the scenes they place.
    pub fn scenes_placing(&self, entry: SceneId) -> BTreeSet<SceneId> {
        let placements = self.placements();
        let mut placing: BTreeSet<SceneId> = (self.nodes_placing(&[entry]).into_iter())
            .filter_map(|node| self.scene_of(node))
            .collect();
        loop {
            let placing_those: Vec<SceneId> = (placements.iter())
                .filter(|(id, placed)| {
                    !placing.contains(*id) && placed.iter().any(|scene| placing.contains(scene))
                })
                .map(|(id, _)| *id)
                .collect();
            if placing_those.is_empty() {
                return placing;
            }
            placing.extend(placing_those);
        }
    }

    /// The scenes the user brought into the project and that load, not those
    /// placed from a library: what the Project lists, sorted by name.
    pub fn imported_scenes(&self) -> Vec<(SceneId, &EntryInProject)> {
        let mut imported: Vec<_> = self
            .copies_and_tables()
            .filter(|(id, scene)| scene.is_brought_in() && self.interface(*id).is_some())
            .collect();
        imported.sort_by_key(|(_, scene)| scene.name());
        imported
    }

    /// What placing the project's entry `entry` needs to know of it; an internal error when the
    /// project holds no such entry, or a module, which nothing places.
    pub fn entry_to_place(&self, entry: SceneId) -> Result<EntryToPlace<'_>> {
        let held = self.scene(entry).with_internal_context(|| {
            format!("placing the entry {entry}, which the project does not hold")
        })?;
        if held.is_module() {
            return Err(internal_error!(
                "placing the module {entry}, which nothing places"
            ));
        }
        let rule = (self.entries.rules.get(&entry)).map(|rule| rule.rule.as_ref());
        let interface = self.entries.scenes.get(entry)?.interface().as_ref();
        Ok(EntryToPlace { interface, rule })
    }

    /// The UiNode placing the project's entry `entry` in the authored scene `into`: the call of a
    /// scene, or in a particle scene, the placing of a rule. Errs as [`Self::entry_to_place`]
    /// does, or when `into` is no authored scene.
    pub fn kind_placing(&self, entry: SceneId, into: SceneId) -> Result<StoredKind> {
        (self.entry_to_place(entry)?).ui_node_placing(entry, self.authored_kind_of(into)?)
    }

    /// The pins of a UiNode placing the project's entry `entry` in the authored scene `into`, as
    /// [`Self::kind_placing`] places it (`EntryToPlace::interface_in`). Errs as `kind_placing`
    /// does.
    pub fn interface_placing(&self, entry: SceneId, into: SceneId) -> Result<InterfaceState> {
        (self.entry_to_place(entry)?).interface_in(self.placement_target(into)?)
    }

    /// Where a UiNode placed in the authored scene `scene` is placed; an internal error when it is
    /// none.
    pub fn placement_target(&self, scene: SceneId) -> Result<PlacementTarget> {
        let kind = self.authored_kind_of(scene)?;
        let dimension = (self
            .scene(scene)
            .and_then(EntryInProject::particle_settings))
        .map(|settings| settings.dimension);
        Ok(PlacementTarget { kind, dimension })
    }

    /// The kind of the authored scene `scene`; an internal error when it is none.
    fn authored_kind_of(&self, scene: SceneId) -> Result<AuthoredSceneKind> {
        (self.scene(scene).and_then(EntryInProject::authored_kind))
            .with_internal_context(|| format!("placing a node in scene {scene}, which holds none"))
    }

    /// Whether the authored scene `into` may hold a UiNode of `kind`, placing
    /// one of the project's entries, the reason why not otherwise: what
    /// `Edit::AddNode` refuses, a cycle of placements included, found in
    /// `placements` ([`Self::placements`], built once for many entries).
    pub fn verify_may_place<P: HoldsPlaced>(
        &self,
        into: SceneId,
        kind: &UiNodeKindOf<P>,
        placements: &Placements,
    ) -> Result<()> {
        self.verify_may_hold(into, kind)?;
        self.verify_places_no_cycle_in(placements, into, kind.scene().as_slice())
    }

    /// Errs, as ours, when `into` is no authored scene, which holds no UiNode.
    pub fn verify_is_authored_scene(&self, into: SceneId) -> Result<()> {
        self.authored_kind_of(into).map(|_| ())
    }

    /// Errs, as the user's, when the authored scene `scene` may not hold a
    /// UiNode of `kind`: a rule, a Table of particles or a pack outside a
    /// particle scene, a pack of another dimension, an Output in one, a rule
    /// placed as a scene none of whose outputs `scene` reads, anything but a
    /// placement of a scene in a Switcher. Errs as ours
    /// when `kind` places a scene's entry as a rule, a module, or packs what
    /// is no particle scene.
    pub fn verify_may_hold<P: HoldsPlaced>(
        &self,
        scene: SceneId,
        kind: &UiNodeKindOf<P>,
    ) -> Result<()> {
        let scene_kind = self.authored_kind_of(scene)?;
        if let Some(entry) = kind.scene()
            && self.scene(entry).is_some()
            && !self.entry_to_place(entry)?.can_be_placed_as_scene()
        {
            return Err(rule_placed_as_a_scene_error(scene_kind));
        }
        if let Some(rule) = kind.rule()
            && self.scene(rule).is_some()
            && !self.entry_to_place(rule)?.is_rule()
        {
            return Err(internal_error!(
                "placing the entry {} as a rule, which it is not",
                rule
            ));
        }
        if let Some(packed) = kind.packed() {
            self.verify_may_pack(scene, scene_kind, packed)?;
        }
        if kind.may_be_placed_in(scene_kind) {
            return Ok(());
        }
        Err(match (scene_kind, kind) {
            (AuthoredSceneKind::Graph, UiNodeKindOf::TableOfParticles(table)) => {
                user_error!("a node graph holds no '{}'", table.table_use.name())
                    .fix("place it in a particle scene")
            }
            (AuthoredSceneKind::Graph, _) => user_error!("a node graph holds no particle rule")
                .fix("place it in a particle scene, or place its Brick as a scene"),
            (AuthoredSceneKind::Particles, _) => {
                user_error!("a particle scene has no Output node: its outputs are its particles")
                    .fix("place it in a node graph")
            }
            // A placement of a scene or an inline one is held anywhere: this is a rule.
            (AuthoredSceneKind::Switcher, UiNodeKindOf::Placement(_)) => {
                rule_placed_as_a_scene_error(scene_kind)
            }
            (AuthoredSceneKind::Switcher, UiNodeKindOf::TableOfParticles(table)) => {
                user_error!("a Switcher holds no '{}'", table.table_use.name())
                    .fix("place it in a particle scene")
            }
            (AuthoredSceneKind::Switcher, _) => {
                user_error!("a Switcher holds only scenes, each in a cell of its grid")
                    .fix("place it in a node graph")
            }
        })
    }

    /// Errs when the scene `into`, of `into_kind`, may not hold a pack of
    /// `packed`: a pack is inlined into its host's system, so only a particle
    /// scene of the same dimension holds one.
    fn verify_may_pack(
        &self,
        into: SceneId,
        into_kind: AuthoredSceneKind,
        packed: SceneId,
    ) -> Result<()> {
        let holder = match into_kind {
            AuthoredSceneKind::Particles => None,
            AuthoredSceneKind::Graph => Some("a node graph"),
            AuthoredSceneKind::Switcher => Some("a Switcher"),
        };
        if let Some(holder) = holder {
            return Err(user_error!("{holder} holds no pack of a particle scene")
                .fix("place the particle scene from the nodes menu's Images tab, as an image"));
        }
        let dimension_of = |entry: SceneId| {
            (self.scene(entry)?.particle_settings()).map(|settings| settings.dimension)
        };
        // A packed scene that no longer exists is not refused here: the UiNode
        // placing it already fails to load.
        if self.scene(packed).is_none() {
            return Ok(());
        }
        let placed = dimension_of(packed)
            .with_internal_context(|| format!("packing the scene {packed}, no particle scene"))?;
        if let Some(into) = dimension_of(into)
            && into != placed
        {
            return Err(user_error!(
                "a {} particle scene is not packed in a {} one",
                placed.label(),
                into.label()
            )
            .fix(format!(
                "pack a {} particle scene, or place this one as an image",
                into.label()
            )));
        }
        Ok(())
    }

    /// `kind`, the id of an Input or Output minted again when the graph
    /// scene `scene` holds another of that id: a parent's wires name it by
    /// that id, so two in one scene would be one.
    pub fn with_slot_id_free_in<P: HoldsPlaced>(
        &self,
        scene: SceneId,
        kind: UiNodeKindOf<P>,
    ) -> UiNodeKindOf<P> {
        kind.with_slot_id_not_in(&self.slot_ids_in(scene))
    }

    /// The ids of the inputs and outputs the authored scene `scene`
    /// declares: those of its Input and Output UiNodes, and a particle
    /// scene's minimum rate, which it declares by itself.
    pub fn slot_ids_in(&self, scene: SceneId) -> Vec<SlotId> {
        let implicit = (self.scene(scene))
            .filter(|scene| scene.authored_kind() == Some(AuthoredSceneKind::Particles))
            .and_then(|_| SlotId::new(MIN_RATE_INPUT).ok());
        self.scene_graph(scene)
            .into_iter()
            .flat_map(|graph| graph.nodes())
            .filter_map(|(_, node)| node.payload.node.kind().slot_id().cloned())
            .chain(implicit)
            .collect()
    }

    /// Whether `node` is an Output UiNode nothing is wired into yet: a
    /// scene being built, which gives nothing to show.
    pub fn is_unwired_output(&self, node: NodeId) -> bool {
        let is_output = self
            .node(node)
            .is_some_and(|node| node.payload.node.kind().as_output().is_some());
        is_output
            && self
                .graph_of(node)
                .is_some_and(|graph| !graph.wires().iter().any(|wire| wire.to.node == node))
    }

    /// Whether `node` is an Input UiNode, inherited or not, whose value no
    /// wire takes anywhere: the scene declares an input nothing reads.
    pub fn is_unused_input(&self, node: NodeId) -> bool {
        let is_input = self.node(node).is_some_and(|node| {
            matches!(
                node.payload.node.kind(),
                UiNodeKind::Input(_) | UiNodeKind::InheritedInput(_)
            )
        });
        is_input
            && self
                .graph_of(node)
                .is_some_and(|graph| !graph.wires().iter().any(|wire| wire.from.node == node))
    }

    /// The scenes holding a graph - node graphs and particle scenes - in their order, each with
    /// its graph.
    pub fn graph_scenes(&self) -> impl Iterator<Item = (SceneId, &EntryInProject, &GraphSource)> {
        let scenes = (self.scenes.iter())
            .filter_map(|(id, scene)| Some((*id, scene, scene.graph_source()?)));
        sorted_by_order(scenes, |(id, _, graph)| (graph.order, *id)).into_iter()
    }

    /// The Switcher scenes, in no particular order.
    pub fn switchers(&self) -> impl Iterator<Item = (SceneId, &EntryInProject, &SwitcherSource)> {
        (self.scenes.iter()).filter_map(|(id, scene)| Some((*id, scene, scene.switcher_source()?)))
    }

    /// The scenes the user authors, of every kind - node graphs, particle scenes and Switchers -
    /// in their order: what the scene bar shows.
    pub fn authored_scenes(&self) -> impl Iterator<Item = (SceneId, &EntryInProject)> {
        let scenes = (self.scenes.iter())
            .filter_map(|(id, scene)| Some((*id, scene, scene.authored_order()?)));
        (sorted_by_order(scenes, |(id, _, order)| (*order, *id)).into_iter())
            .map(|(id, scene, _)| (id, scene))
    }

    /// A scene of any kind.
    pub fn scene(&self, id: SceneId) -> Option<&EntryInProject> {
        self.scenes.get(&id)
    }

    pub fn contains_scene(&self, id: SceneId) -> bool {
        self.scenes.contains_key(&id)
    }

    /// The graph of `scene`; `None` for a copy or an authored table,
    /// or one that is not there.
    pub fn scene_graph(&self, scene: SceneId) -> Option<&Graph<ProjectedNode, NodeId>> {
        Some(self.scenes.get(&scene)?.graph_source()?.graph())
    }

    /// The ISF scenes, for a test.
    #[cfg(test)]
    pub fn isfs(&self) -> impl Iterator<Item = (SceneId, &EntryInProject)> {
        self.copies_and_tables().filter(|(_, scene)| {
            matches!(
                scene.copy_source(),
                Some(CopySource::Scene(SceneCopySource::Isf(_)))
            )
        })
    }

    /// The image scenes, for a test.
    #[cfg(test)]
    pub fn images(&self) -> impl Iterator<Item = (SceneId, &EntryInProject)> {
        self.copies_and_tables().filter(|(_, scene)| {
            matches!(
                scene.copy_source(),
                Some(CopySource::Scene(SceneCopySource::Image(_)))
            )
        })
    }

    /// The graph of the document's one graph scene, for a test that made one.
    #[cfg(test)]
    pub fn graph(&self) -> &Graph<ProjectedNode, NodeId> {
        let mut graphs = self.graph_scenes();
        let (_, _, graph) = graphs.next().expect("the test expects one graph scene");
        assert!(graphs.next().is_none(), "the test expects one graph scene");
        graph.graph()
    }

    /// The scene the UiNode, the placement or the layer `id` is in.
    pub fn scene_of(&self, id: impl Into<HolderId>) -> Option<SceneId> {
        self.scene_of.get(&id.into()).copied()
    }

    /// Whether the input `slot` of `holder` is an Input UiNode's default: what placing its scene
    /// copies onto the placement, then read there, and read by nothing while the scene is placed
    /// (`376-Input Default Mappings.md`).
    pub fn is_input_default(&self, holder: impl Into<HolderId>, slot: &SlotId) -> bool {
        let Some(node) = holder.into().node().and_then(|node| self.node(node)) else {
            return false;
        };
        matches!(node.payload.node.kind(), UiNodeKind::Input(_))
            && input_id(slot.as_str()) == own_value_input()
    }

    /// The input `slot` of `holder`, or why there is no such input.
    pub fn node_input(
        &self,
        holder: impl Into<HolderId>,
        slot: &SlotId,
    ) -> Result<(InputValues<'_>, &InputSlot)> {
        let holder = holder.into();
        let values = (self.input_values(holder))
            .ok_or_else(|| user_error!("{holder} is no longer in the project"))?;
        let input = (values.derived().scene_input(input_id(slot.as_str())))
            .ok_or_else(|| user_error!("{holder} has no input named \"{slot}\""))?;
        Ok((values, input))
    }

    /// What is set on the inputs of `id`, read through its pins (`Holder::input_values`): what
    /// the value store and the controllers read.
    pub fn input_values(&self, id: impl Into<HolderId>) -> Option<InputValues<'_>> {
        Some(self.holder(id)?.input_values())
    }

    /// The entry of a simulation's value store the input `slot` of `holder` is read through while
    /// nothing is wired into it.
    pub fn unwired_input_key(
        &self,
        holder: impl Into<HolderId>,
        slot: &SlotId,
    ) -> Option<ValueKey> {
        let holder = holder.into();
        Some(ValueKey::AuthoredValue {
            scene: self.scene_of(holder)?,
            of: holder.as_authored(),
            slot: SlotPath::of_slot(slot.clone()),
        })
    }

    /// The inputs of `holder` something feeds: a wire, or a placement nested in it.
    pub fn wired_inputs(&self, holder: impl Into<HolderId>) -> BTreeSet<InputId> {
        let holder = holder.into();
        let wired = (holder
            .node()
            .and_then(|node| Some((node, self.graph_of(node)?))))
        .into_iter()
        .flat_map(|(node, graph)| (graph.wires().iter()).filter(move |wire| wire.to.node == node))
        .map(|wire| wire.to.input);
        let nested = (self.nested_in_inputs_of(holder).into_iter())
            .flat_map(|nested| nested.keys())
            .map(|input| input_id(input.as_str()));
        wired.chain(nested).collect()
    }

    /// Whether the input `slot` of `holder` is used, as its `used_when` says from the values of
    /// the inputs it reads: a wired one's is unknown, which counts as holding.
    pub fn is_input_used(&self, holder: impl Into<HolderId>, slot: &InputSlot) -> bool {
        let node = holder.into();
        let Some(condition) = &slot.contract.used_when else {
            return true;
        };
        let values = self.input_values(node);
        let wired = self.wired_inputs(node);
        condition.holds(&|controller: &SlotId| {
            let input = input_id(controller.as_str());
            if wired.contains(&input) {
                return None;
            }
            let values = values?;
            let controller = values.derived().scene_input(input)?;
            (values.slot_value_if_it_fits(controller)).or(controller
                .fields(values.derived().dimension())
                .default
                .as_ref())
        })
    }

    /// The graph the UiNode `node` is in.
    pub fn graph_of(&self, node: NodeId) -> Option<&Graph<ProjectedNode, NodeId>> {
        self.scene_graph(self.scene_of(node)?)
    }

    /// The UiNode `id` of a canvas, with what the projection derives of it; `None` for a
    /// placement nested in an input ([`Self::placement`]).
    pub fn node(&self, id: NodeId) -> Option<&Node<ProjectedNode>> {
        self.graph_source_of(id)?.node(id)
    }

    /// What the projection derives of `id`: its pins.
    pub fn derived(&self, id: impl Into<HolderId>) -> Option<&Derived> {
        Some(self.holder(id)?.derived())
    }

    /// What `id` is called (`Holder::name`); `None` once it is gone.
    pub fn name_of(&self, id: impl Into<HolderId>) -> Option<String> {
        Some(self.holder(id)?.name(self.entries()))
    }

    /// The scene placed as `id`, and where: what the Inspector and the commands on a placement
    /// edit, wherever it is placed - on a canvas, or nested in an input of another placement.
    /// `None` for a UiNode intrinsic to its scene, or none of that id.
    pub fn placement(&self, id: NodeId) -> Option<PlacementView<'_>> {
        if let Some(switcher) = self.switcher_source_of(id) {
            return switcher.placement_view(self.scene_of(id)?, id);
        }
        let source = self.graph_source_of(id)?;
        if let Some(node) = source.node(id) {
            return Some(PlacementView {
                placement: node.payload.node.kind().placement()?,
                at: PlacementAt::OnCanvas {
                    scene: self.scene_of(id)?,
                },
            });
        }
        if let Some(held) = source.held(id) {
            return Some(PlacementView {
                placement: &held.placement,
                at: PlacementAt::Held {
                    scene: self.scene_of(id)?,
                    held_by: held.held_by,
                },
            });
        }
        let at = source.nested_at(id)?;
        Some(PlacementView {
            placement: source.nested_placement(&at.path)?,
            at: PlacementAt::Nested {
                owner: at.holder,
                input: at.input.clone(),
            },
        })
    }

    /// Where the placement `id` nested in an input is; `None` for a canvas UiNode or a clip.
    pub fn nested_at(&self, id: NodeId) -> Option<&NestedAt> {
        match self.switcher_source_of(id) {
            Some(switcher) => switcher.nested_at(id),
            None => self.graph_source_of(id)?.nested_at(id),
        }
    }

    /// The placements nested in the inputs of `holder`, by input.
    pub fn nested_in_inputs_of(
        &self,
        holder: impl Into<HolderId>,
    ) -> Option<&BTreeMap<SlotId, NestedPlacement>> {
        Some(self.holder(holder)?.nested())
    }

    /// The values to set on the inputs of a UiNode or a placement becoming one of `kind`,
    /// by input - `placed` being it before, `None` for a new one:
    /// the default set on each Input of the authored scene it places, copied so
    /// that a later change of that default leaves the UiNode rendering as
    /// before. None for an input of `placed` holding a value already, nor
    /// when `placed` placed that scene already, nor for a UiNode placing a
    /// scene of another format, whose defaults are its interface's. Every
    /// edit placing a scene writes them, so none forgets to.
    pub(super) fn defaults_copied_onto<P: HoldsPlaced>(
        &self,
        kind: &UiNodeKindOf<P>,
        placed: Option<NodeId>,
    ) -> BTreeMap<InputId, Value> {
        let placed_scene = placed.and_then(|placed| self.stored_kind(placed));
        if placed_scene.is_some_and(|placed| placed.scene() == kind.scene()) {
            return BTreeMap::new();
        }
        let placed = placed.and_then(|placed| self.input_values(placed));
        let Some(graph) = (kind.scene()).and_then(|scene| self.scenes.get(&scene)?.graph_source())
        else {
            return BTreeMap::new();
        };
        graph
            .nodes()
            .filter_map(|(_, node)| {
                let UiNodeKind::Input(input) = node.payload.node.kind() else {
                    return None;
                };
                let input = input_id(input.id.as_str());
                if placed.is_some_and(|placed| placed.slot_value(input).is_some()) {
                    return None;
                }
                let (default, _) = node.payload.input_values().own_value()?;
                Some((input, default.into_owned()))
            })
            .collect()
    }

    pub fn contains(&self, id: impl Into<HolderId>) -> bool {
        self.scene_of.contains_key(&id.into())
    }

    /// Every UiNode, of every scene.
    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &Node<ProjectedNode>)> {
        self.scenes
            .values()
            .filter_map(EntryInProject::graph_source)
            .flat_map(GraphSource::nodes)
    }

    pub(crate) fn loro(&self) -> &LoroDoc {
        &self.loro
    }

    /// The document a project file holds, with its entries read from files
    /// derived off the UI thread (`derive_entries`).
    pub fn from_loro(loro: LoroDoc, derived: DerivedEntries) -> Result<Self> {
        let mut document = Self::of(loro);
        document.entries = derived;
        document.project()?;
        Ok(document)
    }

    /// How many changes this session made: what its segments hold once
    /// saved.
    pub(crate) fn own_change_count(&self) -> i32 {
        let peer = self.loro.peer_id();
        self.loro.oplog_vv().get(&peer).copied().unwrap_or(0)
    }

    /// This session's changes after its first `written`, and how many it
    /// made then. `None` when there are none: what other sessions wrote is
    /// in their own segments, never this one's to write.
    pub(crate) fn own_changes_since(&self, written: i32) -> Result<Option<(Vec<u8>, i32)>> {
        let count = self.own_change_count();
        if count <= written {
            return Ok(None);
        }
        let span = IdSpan::new(self.loro.peer_id(), written, count);
        let changes = self
            .loro
            .export(ExportMode::updates_in_range(vec![span]))
            .internal_context("could not export the document's changes")?;
        Ok(Some((changes, count)))
    }

    /// Everything the document holds, as an update another peer imports.
    #[cfg(test)]
    pub(crate) fn export(&self) -> Vec<u8> {
        self.loro.export(ExportMode::all_updates()).unwrap()
    }

    /// Merges other peers' updates in - records read from their segments.
    /// Projects only when they brought something: a record read again, or
    /// merged already through another file, changes nothing.
    pub(crate) fn import(&mut self, updates: &[Vec<u8>]) -> Result<Changes> {
        let before = self.loro.oplog_vv();
        self.loro
            .import_batch(updates)
            .internal_context("could not merge another session's changes")?;
        if self.loro.oplog_vv() == before {
            return Ok(Changes::default());
        }
        self.project_touched()
    }

    /// Applies `edits`, all or none, off the undo history: what the editor
    /// does by itself, which nobody asked for - recording who this session
    /// is, a hot reload, a project file's own edit, sharing which files are
    /// missing.
    pub(crate) fn apply_unrecorded(&mut self, edits: Vec<Edit>) -> Result<()> {
        if edits.is_empty() {
            return Ok(());
        }
        let before = self.loro.oplog_frontiers();
        let origin = self.edit_origin.replace(UNRECORDED);
        let applied = edits.into_iter().try_for_each(|edit| edit.apply(self));
        self.edit_origin = origin;
        match applied {
            Ok(()) => Ok(()),
            Err(error) => {
                self.revert_to(&before, UNRECORDED)?;
                Err(error)
            }
        }
    }

    /// Whether something was written and not committed: what an edit that
    /// failed part-way leaves.
    pub(crate) fn has_uncommitted_writes(&self) -> bool {
        self.loro.get_pending_txn_len() > 0
    }

    /// Sets what runs right before the next recorded commit of an edit,
    /// once, or clears it.
    pub(crate) fn set_before_first_commit(&mut self, hook: Option<BeforeFirstCommit>) {
        self.before_first_commit = hook;
    }

    /// Commits what an edit wrote, under the edits' origin, so what reads the
    /// document next - the command's next edit - finds it. Runs what must
    /// precede a command's first recorded commit: an unrecorded one opens no
    /// undo entry.
    pub(crate) fn commit_edit(&mut self) -> Result<()> {
        if !self.has_uncommitted_writes() {
            return Ok(());
        }
        if self.edit_origin.is_none()
            && let Some(before_first_commit) = self.before_first_commit.take()
        {
            before_first_commit()?;
        }
        self.commit(self.edit_origin)?;
        Ok(())
    }

    /// Commits what was written since the last commit, under `origin` when
    /// it must stay off the undo stack, and projects what it touched.
    pub(crate) fn commit(&mut self, origin: Option<&str>) -> Result<Changes> {
        if let Some(origin) = origin {
            self.loro.set_next_commit_origin(origin);
        }
        self.loro.commit();
        self.project_touched()
    }

    /// Takes the document back to `version`, for a command that failed
    /// part-way, under an `origin` that keeps it off the undo stack.
    pub(crate) fn revert_to(&mut self, version: &Frontiers, origin: &str) -> Result<()> {
        self.commit(Some(origin))?;
        self.loro
            .revert_to(version)
            .internal_context("could not take back a command that failed")?;
        self.commit(Some(origin))?;
        Ok(())
    }

    /// What an undo or a redo leaves to do once Loro has run it: keep the
    /// changes of others it reverted, under an `origin` that keeps that off
    /// the undo stack, then project. `before` is the document before it.
    pub(crate) fn finish_undo(&mut self, before: &LoroDoc, origin: &str) -> Result<Changes> {
        let mut changes = self.project_touched()?;
        store::keep_others_changes(&self.loro, before)?;
        changes.extend(self.commit(Some(origin))?);
        Ok(changes)
    }

    /// Where a new authored scene goes: after every other.
    pub(crate) fn next_scene_order(&self) -> f64 {
        order_after_last(
            self.scenes
                .values()
                .filter_map(EntryInProject::authored_order),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use scene_format::EntryMetadata;

    fn document() -> (Document, AuthoredIdMinter) {
        (Document::new(), AuthoredIdMinter::new().unwrap())
    }

    /// `audio.fs` declares an audio input and an image one, and the compiler
    /// gives a pin to only the image - so the editor draws only the image.
    #[test]
    fn an_audio_input_declares_no_pin() {
        let (mut document, mut minter) = document();
        let post = place(&mut document, &mut minter, "audio.fs");
        let names: Vec<&str> = document
            .node(post)
            .unwrap()
            .payload
            .derived()
            .scene_inputs()
            .map(|slot| slot.contract.id.as_str())
            .collect();
        assert_eq!(names, vec!["input_image"]);
    }

    #[test]
    fn a_wire_translates_to_the_input_it_was_drawn_against() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(generator, post, "input_image"));

        let ui_graph = document
            .to_ui_graph(document.scene_of(post).unwrap())
            .unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input.to_string(), "input_image");
        assert_eq!(ui_graph.nodes[ui_graph.connections[0].to.0].id(), post);
    }

    /// The bug the positional translation had: editing a shader so its inputs
    /// change position must leave every wire on the input it was drawn against.
    #[test]
    fn reordering_a_shaders_inputs_leaves_wires_on_their_input() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "input_image"));

        update_copy(&mut document, "float_then_image.fs", POST_PROCESS_REORDERED);

        let ui_graph = document
            .to_ui_graph(document.scene_of(post).unwrap())
            .unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input.to_string(), "input_image");
    }

    /// Hidden rather than rewired to whatever input took its place, and kept:
    /// putting the input back brings the wire back.
    #[test]
    fn a_wire_into_an_input_the_shader_lost_is_hidden_until_it_comes_back() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "amount"));

        // `amount` is gone, `input_image` sits where it used to be.
        update_copy(
            &mut document,
            "float_then_image.fs",
            POST_PROCESS_WITH_AUDIO,
        );

        // The wires of the generator: the default function now placed into `input_image` is
        // wired too.
        let from_generator = |document: &Document| {
            (document.graph().wires().iter())
                .filter(|wire| wire.from.node == generator)
                .count()
        };
        assert_eq!(from_generator(&document), 0);
        let ui_graph = document
            .to_ui_graph(document.scene_of(post).unwrap())
            .unwrap();
        // What is nested in an input is no connection: the placement is nested.
        assert_eq!(ui_graph.connections.len(), document.graph().wires().len());

        update_copy(
            &mut document,
            "float_then_image.fs",
            POST_PROCESS_WITH_FLOAT,
        );
        assert_eq!(from_generator(&document), 1);
    }

    /// A project runs its own copies: its library file gone, the UiNodes it
    /// placed keep their pins and their wires.
    #[test]
    fn a_node_outlives_its_library_file() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "input_image"));

        assert_eq!(document.graph().wires().len(), 1);
        assert!(
            document
                .node(post)
                .unwrap()
                .payload
                .derived()
                .scene_inputs()
                .next()
                .is_some()
        );
    }

    /// Two placements of one scene are told apart where they are shown.
    #[test]
    fn each_placed_node_gets_its_own_label() {
        let (mut document, mut minter) = document();
        place(&mut document, &mut minter, "generator.fs");
        let second = place(&mut document, &mut minter, "generator.fs");

        let ui_graph = document
            .to_ui_graph(document.scene_of(second).unwrap())
            .unwrap();
        assert_ne!(ui_graph.nodes[0].label(), ui_graph.nodes[1].label());
    }

    /// Merging what the document holds already - a record read again, or
    /// that came through another file too - changes nothing, so nothing is
    /// projected again.
    #[test]
    fn an_import_that_brings_nothing_projects_nothing() {
        let (mut document, mut minter) = document();
        place(&mut document, &mut minter, "generator.fs");
        let everything = document.export();
        let mut other = Document::new();
        other.import(std::slice::from_ref(&everything)).unwrap();
        let revision = other.revision();
        other.import(&[everything]).unwrap();
        assert_eq!(other.revision(), revision);
    }

    /// Where a UiNode sits means nothing: moving it derives nothing again,
    /// while removing it does.
    #[test]
    fn moving_a_node_leaves_the_revision() {
        let (mut document, mut minter) = document();
        let id = place(&mut document, &mut minter, "generator.fs");
        let revision = document.revision();
        Edit::MoveNode {
            id,
            to: egui::pos2(40.0, 10.0),
        }
        .apply(&mut document)
        .unwrap();
        assert_eq!(document.revision(), revision);
        assert_eq!(document.node(id).unwrap().pos, egui::pos2(40.0, 10.0));
        Edit::RemoveNode(id).apply(&mut document).unwrap();
        assert_ne!(document.revision(), revision);
    }

    /// Two sessions must never mint the same id, or a document merged from
    /// both - or a peer's edit - would address the wrong UiNode.
    #[test]
    fn two_minters_never_agree() {
        let (mut first, mut second) = (
            AuthoredIdMinter::new().unwrap(),
            AuthoredIdMinter::new().unwrap(),
        );
        assert_ne!(first.mint::<NodeId>(), second.mint());
    }

    /// An image is a scene a UiNode runs, outputting the image its file holds;
    /// a new revision of the file recompiles what shows it.
    #[test]
    fn a_node_runs_an_image_and_an_updated_file_recompiles_it() {
        let (mut document, mut minter) = document();
        let asset_id = AssetId::new().unwrap();
        let asset = Asset {
            file: AssetFile::Stored {
                extension: "png".to_owned(),
            },
            copy_from: None,
            content_hash: None,
            revision: 0,
            refreshed_by: None,
        };
        Edit::AddAsset {
            id: asset_id,
            asset: asset.clone(),
        }
        .apply(&mut document)
        .unwrap();
        let image = new_scene_id().unwrap();
        Edit::AddCopy {
            id: image,
            scene: PortableScene {
                name: "sunset.png".to_owned(),
                origin: None,
                metadata: EntryMetadata::default(),
                dependencies: Dependencies::default(),
                source: CopySource::Scene(SceneCopySource::Image(image_file::ImageSource {
                    image: asset_id,
                })),
            },
        }
        .apply(&mut document)
        .unwrap();
        let id = minter.mint();
        Edit::AddNode {
            id,
            scene: scene(&mut document),
            kind: StoredKind::placing_scene(image),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        assert!(
            document
                .node(id)
                .unwrap()
                .payload
                .derived()
                .interface()
                .is_some_and(|interface| !interface.outputs.is_empty())
        );

        let key = |document: &Document| {
            let scene = document.scene_of(id).unwrap();
            document.compiled_scene_key(scene).unwrap()
        };
        let before = key(&document);
        Edit::UpdateAsset {
            id: asset_id,
            asset: Asset {
                revision: 1,
                ..asset
            },
        }
        .apply(&mut document)
        .unwrap();
        assert_ne!(key(&document), before);
    }
}
