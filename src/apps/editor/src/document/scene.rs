//! An entry of the project, whatever its format: a scene - a node graph or a
//! particle scene the user authors, an ISF, an image, a built-in one - or a
//! particle rule, which no scene is but which UiNodes place alike. Every kind
//! has a name, a folder, metadata and, unless the user authored it, the
//! origin it came from; an entry read from a file locates the files it reads
//! at assets of the project, so nothing it reads stays where it came from. See
//! `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::store::StoredHeld;
use super::{
    AssetId, AuthoredIdMinter, Dependencies, Edit, HeldBy, HolderId, NestedPath, NestedPlacement,
    NodeId, Placement, ProjectedNode, ProjectedPlug, SceneId, SwitcherSource, WireInto,
};
use compiler::ModulePath;
use coollab_formats::{AuthoredSceneKind, GraphTemplate, ParticleSceneSettings, UiNodeKind};
use coollab_scenes::{CopySource, LibraryEntry, SceneLibrary, VersionsBefore};
use egui::Pos2;
use egui_noodle::OutputId;
use egui_noodle::{Graph, IdInUse, InPin, InputId, Node, Wire};
use scene_format::{EntryMetadata, FileOnDisk, read_sidecar_of};
use serde::{Deserialize, Serialize};
use slots::SlotId;
use slots::{Conversion, Interface, ResolutionScale};
use slots::{DefaultFunction, LibraryEntryId};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use table::AuthoredTable;
use utils::{Result, internal_error};

/// An entry as the project holds it; an authored scene's graph as the
/// canvas shows it by default.
pub struct EntryInProject<G = GraphSource, S = SwitcherSource> {
    pub(super) name: String,
    /// What it is filed under: what folders are for the user - `"Clips/Day 1"`.
    pub(super) folder: Option<String>,
    /// Its own, never read from its origin when shown: a project stands on
    /// its own (`288-Entry Metadata.md`).
    pub(super) metadata: EntryMetadata,
    /// `None` for what the user authored, moved in or linked: nothing to
    /// update it from.
    pub(super) origin: Option<Origin>,
    /// For a copy: the copies its default functions and imports resolve to. For an authored
    /// graph or particle scene, those its Inputs' default functions resolve to
    /// (`Document::owned_entry_copy_edits`). Empty for an authored table.
    pub(super) dependencies: Dependencies,
    pub(super) source: EntrySource<G, S>,
}

/// What an entry is made of: a graph - a node graph's, a particle scene's -
/// and a table are the editor's own, mergeable structures; a copy's source is
/// what its format holds, replaced whole, its files located at the project's
/// assets - a built-in scene's, its id, reading no file. Generic over the form
/// of its graph and of its Switcher: parsed as the editor shows them (`GraphSource`,
/// `SwitcherSource`), or as the Loro document holds them, their placements unparsed
/// (`store::StoredGraph`, `store::StoredSwitcher`). Not generic over
/// where files are, as a library's sources are: only the project holds
/// graphs today. See `214-Scene Formats.md`.
pub enum EntrySource<G = GraphSource, S = SwitcherSource> {
    Graph(G),
    /// A particle scene: a graph of the node graph's form, and its settings.
    Particles {
        graph: G,
        settings: ParticleSceneSettings,
    },
    /// A grid of clips, each layer showing one at a time (`coollab_formats::Switcher`).
    Switcher(S),
    Copy(CopySource<AssetId>),
    AuthoredTable(AuthoredTable),
}

/// What sets an authored scene apart, besides what it holds: a node graph, a
/// particle scene of its settings, or a Switcher. What a scene is made of, and what a
/// `.coollab-scene` file says it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuthoredSceneSpec {
    Graph,
    Particles(
        #[schemars(with = "crate::command::schema::ParticleSceneSettings")] ParticleSceneSettings,
    ),
    Switcher,
}

impl AuthoredSceneSpec {
    /// The kind of scene its placements are placed in.
    pub fn kind(self) -> AuthoredSceneKind {
        match self {
            AuthoredSceneSpec::Graph => AuthoredSceneKind::Graph,
            AuthoredSceneSpec::Particles(_) => AuthoredSceneKind::Particles,
            AuthoredSceneSpec::Switcher => AuthoredSceneKind::Switcher,
        }
    }
}

/// The edits adding the node graph `id`, named `name`, holding the UiNodes
/// of `template`: its inputs stacked on the left, its outputs on the right.
pub fn graph_scene_edits(
    id: SceneId,
    name: String,
    template: GraphTemplate,
    node_ids: &mut AuthoredIdMinter,
) -> Vec<Edit> {
    const COLUMN_X: f32 = 300.0;
    const ROW_HEIGHT: f32 = 120.0;

    let mut edits = vec![Edit::AddScene {
        id,
        name,
        spec: AuthoredSceneSpec::Graph,
        metadata: EntryMetadata::default(),
    }];
    let (mut inputs, mut outputs) = (0.0, 0.0);
    for kind in template.ui_nodes::<()>() {
        let (row, x) = match kind {
            UiNodeKind::Output(_) => (&mut outputs, COLUMN_X),
            _ => (&mut inputs, -COLUMN_X),
        };
        let pos = Pos2::new(x, *row * ROW_HEIGHT);
        *row += 1.0;
        edits.push(Edit::AddNode {
            id: node_ids.mint(),
            scene: id,
            kind: kind.to_stored(),
            pos,
        });
    }
    edits
}

/// A node graph the user authors, as the canvas shows it.
pub struct GraphSource {
    /// Where it sits among the graphs: listed by increasing order.
    pub(super) order: f64,
    /// The user's trade of the whole scene's image for speed (`UiGraph::resolution_scale`).
    pub(super) resolution_scale: ResolutionScale,
    /// Each UiNode with what the projection derives of it.
    pub(super) graph: Graph<ProjectedNode, NodeId>,
    /// Every wire the document holds in the scene, those the graph hides
    /// included - into an input its UiNode no longer declares - so they come
    /// back with their input.
    pub(super) stored_wires: BTreeSet<Wire<NodeId>>,
    /// The conversion the user chose on each wire the document holds that
    /// has one, by its input.
    pub(super) conversions: BTreeMap<InPin<NodeId>, Conversion>,
    /// What each wire shown takes to plug, by its input: derived with the
    /// UiNodes' placements.
    pub(super) plugs: BTreeMap<InPin<NodeId>, ProjectedPlug>,
    /// What it holds off its canvas, by id: its renderer, and the steps of its wires' bridges.
    pub(super) held: BTreeMap<NodeId, HeldPlacement>,
    /// Its renderer among [`Self::held`], derived with it.
    renderer: Option<NodeId>,
    /// The steps of each bridge among [`Self::held`], by the input of its wire then by hop,
    /// derived with it.
    bridges: BTreeMap<InPin<NodeId>, BTreeMap<u8, NodeId>>,
    /// Where each placement nested in an input of a UiNode of the canvas, or of a placement it
    /// holds off it, is, at any depth, by its id: what reaches one by its id
    /// (`Document::placement`). Projected with what holds it.
    pub(super) nested: BTreeMap<NodeId, NestedAt>,
    /// The UiNode wired into each input, by [`Self::held_wires`], derived with them.
    pub(super) wired_into: BTreeMap<InPin<NodeId>, NodeId>,
}

/// Where a placement nested in an input is ([`GraphSource::nested`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NestedAt {
    pub path: NestedPath,
    /// What holds the input it feeds: its path's root, or a placement nested in it.
    pub holder: HolderId,
    /// The input of `holder` it feeds: the last of its path.
    pub input: SlotId,
    /// The output it was wired from into that input, as the document stores it, which its pins
    /// resolve: `None` but for one nested from a wire (collapsed, pasted). Its scene's interface
    /// says which output feeds the input (`Document::nested_output`): this one counts only where
    /// several fit it. A document of format 15 or older stores one on every placement nested in
    /// an input, often of a scene picked there before, which its scene no longer has.
    pub chosen_output: Option<OutputId>,
    /// Whether the document stores it as a document of format 13 or older did: a UiNode of its
    /// own beside its holder, its owner `Owner::Input`, with a wire into the input it feeds.
    pub(super) of_an_older_format: bool,
}

/// A placement a graph holds off its canvas ([`GraphSource::held`]), which the canvas shows
/// inside what holds it.
#[derive(Clone, Debug)]
pub struct HeldPlacement {
    pub placement: Placement,
    pub held_by: HeldBy<InPin<NodeId>>,
    /// Whether the document stores it as a document of format 14 or older did: a UiNode of its
    /// own on the canvas, its owner the scene or the wire.
    pub(super) of_an_older_format: bool,
    /// What the document stores of it, a UiNode's map: the same read again changes nothing.
    raw: serde_json::Value,
}

impl HeldPlacement {
    /// `placement`, read from `stored`.
    pub(super) fn new(placement: Placement, stored: StoredHeld) -> Self {
        let StoredHeld {
            held_by,
            raw,
            of_an_older_format,
        } = stored;
        Self {
            placement,
            held_by,
            of_an_older_format,
            raw,
        }
    }

    /// Whether it was read from what `stored` holds.
    pub(super) fn is_stored_as(&self, stored: &StoredHeld) -> bool {
        let StoredHeld {
            held_by,
            raw,
            of_an_older_format,
        } = stored;
        self.held_by == *held_by
            && self.of_an_older_format == *of_an_older_format
            && self.raw == *raw
    }
}

/// A copy, as it travels: what an edit adds, what the clipboard
/// carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PortableScene {
    pub name: String,
    pub origin: Option<Origin>,
    pub metadata: EntryMetadata,
    pub source: CopySource<AssetId>,
    /// Named by the ids of the document it travels from: whoever adds it renames them.
    pub dependencies: Dependencies,
}

/// Where a scene that was not authored comes from, and what it held then:
/// its origin holding something else is an update to offer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Placed from a library: one of the copies no list shows.
    Library {
        entry: LibraryEntryId,
        /// `LibraryEntry::version_hash`: its source's, with the versions of the modules it
        /// imports.
        #[serde(with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        version_hash: u64,
    },
    /// Imported from a file of the user's.
    File {
        path: PathBuf,
        /// `CopySource::version_hash`, with the versions of the library's modules it imports
        /// (`FileContent::origin_in`).
        #[serde(with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        version_hash: u64,
        /// `CopySource::version_hash` alone: what tells an edit of the file's own text or bytes
        /// from a change of a module it imports (`Document::is_own_source_changed`).
        #[serde(with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        source_hash: u64,
    },
}

/// A version of what a scene came from: what adding or updating it brings.
#[derive(Clone, Debug)]
pub struct NewVersion {
    pub origin: Origin,
    pub source: CopySource<FileOnDisk>,
    /// What its origin says of it, which the scene is given with it.
    pub metadata: EntryMetadata,
    /// The library entries its inputs place as their default functions
    /// (`slots::InputSlot::default_function`), and the modules its code imports: what adding or
    /// updating it copies along (`Document::add_edits`).
    pub default_functions: Vec<LibraryEntryId>,
    pub imports: Vec<ModulePath>,
}

impl<G, S> EntryInProject<G, S> {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn folder(&self) -> Option<&str> {
        self.folder.as_deref()
    }

    pub fn metadata(&self) -> &EntryMetadata {
        &self.metadata
    }

    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }

    /// The copies its default functions and imports resolve to, for a copy; empty otherwise.
    pub fn dependencies(&self) -> &Dependencies {
        &self.dependencies
    }

    /// Its source, for a copy; `None` for an authored scene or table.
    pub fn copy_source(&self) -> Option<&CopySource<AssetId>> {
        self.source.copy_source()
    }

    /// Its graph, for an authored scene: a node graph's or a particle
    /// scene's.
    pub fn graph_source(&self) -> Option<&G> {
        self.source.graph_source()
    }

    /// Its Switcher, for a Switcher scene.
    pub fn switcher_source(&self) -> Option<&S> {
        match &self.source {
            EntrySource::Switcher(switcher) => Some(switcher),
            EntrySource::Graph(_)
            | EntrySource::Particles { .. }
            | EntrySource::Copy(_)
            | EntrySource::AuthoredTable(_) => None,
        }
    }

    /// Its kind, for an authored scene.
    pub fn authored_kind(&self) -> Option<AuthoredSceneKind> {
        self.authored_spec().map(AuthoredSceneSpec::kind)
    }

    /// What sets it apart besides its graph, for an authored scene.
    pub fn authored_spec(&self) -> Option<AuthoredSceneSpec> {
        match &self.source {
            EntrySource::Graph(_) => Some(AuthoredSceneSpec::Graph),
            EntrySource::Particles { settings, .. } => {
                Some(AuthoredSceneSpec::Particles(*settings))
            }
            EntrySource::Switcher(_) => Some(AuthoredSceneSpec::Switcher),
            EntrySource::Copy(_) | EntrySource::AuthoredTable(_) => None,
        }
    }

    /// Whether it is a module's copy, which nothing places.
    pub fn is_module(&self) -> bool {
        self.source.is_module()
    }

    /// Its settings, for a particle scene.
    pub fn particle_settings(&self) -> Option<ParticleSceneSettings> {
        match &self.source {
            EntrySource::Particles { settings, .. } => Some(*settings),
            EntrySource::Graph(_)
            | EntrySource::Switcher(_)
            | EntrySource::Copy(_)
            | EntrySource::AuthoredTable(_) => None,
        }
    }

    pub fn is_particle_scene(&self) -> bool {
        self.particle_settings().is_some()
    }

    /// Its table, for an authored one.
    pub fn table(&self) -> Option<&AuthoredTable> {
        match &self.source {
            EntrySource::AuthoredTable(table) => Some(table),
            EntrySource::Graph(_)
            | EntrySource::Particles { .. }
            | EntrySource::Switcher(_)
            | EntrySource::Copy(_) => None,
        }
    }

    /// The files a UiNode running it reads.
    pub fn assets(&self) -> Vec<AssetId> {
        self.copy_source()
            .map(|source| source.files_by_name().map(|(_, asset)| *asset).collect())
            .unwrap_or_default()
    }

    /// Whether a UiNode places it as one of the project's own entries: a scene the user authored,
    /// of any kind, or what they brought in. Never a module, which code imports, nor a copy of a
    /// library entry, which the library's entry stands for.
    pub fn is_placeable_from_project(&self) -> bool {
        !self.is_module() && !matches!(self.origin, Some(Origin::Library { .. }))
    }

    /// Whether the Project lists it: what [`Self::is_placeable_from_project`] says, but an
    /// authored scene, which the scene bar lists - a copy or an authored table.
    pub fn is_brought_in(&self) -> bool {
        self.authored_spec().is_none() && self.is_placeable_from_project()
    }
}

impl EntryInProject {
    /// Where it sits among the authored scenes the scene view shows, listed by increasing order;
    /// `None` for a copy or an authored table.
    pub fn authored_order(&self) -> Option<f64> {
        match &self.source {
            EntrySource::Graph(graph) | EntrySource::Particles { graph, .. } => Some(graph.order),
            EntrySource::Switcher(switcher) => Some(switcher.order()),
            EntrySource::Copy(_) | EntrySource::AuthoredTable(_) => None,
        }
    }
}

impl<G, S> EntrySource<G, S> {
    /// Its source, for a copy.
    pub fn copy_source(&self) -> Option<&CopySource<AssetId>> {
        match self {
            EntrySource::Graph(_)
            | EntrySource::Particles { .. }
            | EntrySource::Switcher(_)
            | EntrySource::AuthoredTable(_) => None,
            EntrySource::Copy(source) => Some(source),
        }
    }

    /// Its graph, for an authored scene.
    pub fn graph_source(&self) -> Option<&G> {
        match self {
            EntrySource::Graph(graph) | EntrySource::Particles { graph, .. } => Some(graph),
            EntrySource::Switcher(_) | EntrySource::Copy(_) | EntrySource::AuthoredTable(_) => None,
        }
    }

    /// Its graph, for an authored scene, to project into.
    pub(super) fn graph_source_mut(&mut self) -> Option<&mut G> {
        match self {
            EntrySource::Graph(graph) | EntrySource::Particles { graph, .. } => Some(graph),
            EntrySource::Switcher(_) | EntrySource::Copy(_) | EntrySource::AuthoredTable(_) => None,
        }
    }

    /// Its Switcher, for a Switcher scene, to project into.
    pub(super) fn switcher_source_mut(&mut self) -> Option<&mut S> {
        match self {
            EntrySource::Switcher(switcher) => Some(switcher),
            EntrySource::Graph(_)
            | EntrySource::Particles { .. }
            | EntrySource::Copy(_)
            | EntrySource::AuthoredTable(_) => None,
        }
    }

    /// Whether it is a module's copy, which nothing places.
    pub fn is_module(&self) -> bool {
        match self {
            EntrySource::Graph(_)
            | EntrySource::Particles { .. }
            | EntrySource::Switcher(_)
            | EntrySource::AuthoredTable(_) => false,
            EntrySource::Copy(source) => source.is_module(),
        }
    }
}

impl GraphSource {
    pub(super) fn new(order: f64, resolution_scale: ResolutionScale) -> Self {
        Self {
            order,
            resolution_scale,
            graph: Graph::new(),
            stored_wires: BTreeSet::new(),
            conversions: BTreeMap::new(),
            plugs: BTreeMap::new(),
            held: BTreeMap::new(),
            renderer: None,
            bridges: BTreeMap::new(),
            nested: BTreeMap::new(),
            wired_into: BTreeMap::new(),
        }
    }

    /// Its indexes of [`Self::held`], [`Self::renderer`] and [`Self::bridges`], derived again.
    pub(super) fn index_held(&mut self) {
        self.renderer = None;
        self.bridges.clear();
        for (id, held) in &self.held {
            match held.held_by {
                HeldBy::Renderer => self.renderer = Some(*id),
                HeldBy::BridgeStep { wire, hop } => {
                    self.bridges.entry(wire).or_default().insert(hop, *id);
                }
            }
        }
    }

    /// Every wire of the user's the document holds in the scene, those the graph hides included,
    /// but those from a placement a document of format 13 or older nests in the input it feeds,
    /// which nesting it holds ([`NestedAt::of_an_older_format`]).
    pub(super) fn held_wires(&self) -> impl Iterator<Item = Wire<NodeId>> + '_ {
        (self.stored_wires.iter().copied())
            .filter(|wire| !self.nested.contains_key(&wire.from.node))
    }

    /// Its index [`Self::wired_into`] derived again from its wires.
    pub(super) fn refresh_indexes(&mut self) {
        self.wired_into = (self.held_wires())
            .map(|wire| (wire.to, wire.from.node))
            .collect();
    }

    /// Read-only. Every change goes through an [`super::Edit`].
    pub fn graph(&self) -> &Graph<ProjectedNode, NodeId> {
        &self.graph
    }

    /// The UiNode `id` of the canvas, with what the projection derives of it.
    pub fn node(&self, id: NodeId) -> Option<&Node<ProjectedNode>> {
        self.graph.node(id)
    }

    /// Where the placement `id` nested in an input is; `None` for a canvas UiNode.
    pub fn nested_at(&self, id: NodeId) -> Option<&NestedAt> {
        self.nested.get(&id)
    }

    /// The placement `id` it holds off its canvas.
    pub fn held(&self, id: NodeId) -> Option<&HeldPlacement> {
        self.held.get(&id)
    }

    /// The wire into `pin`, named by the slot it goes into: `None` while its UiNode's pins are not
    /// known yet, and for a wire into an input its UiNode no longer declares, or into a member of
    /// one, which no bridge routes ([`super::wire_pin`] names it back).
    pub fn wire_into(&self, pin: InPin<NodeId>) -> Option<WireInto> {
        let path = &self
            .node(pin.node)?
            .payload
            .derived()
            .input_pin(pin.input)?
            .path;
        (path.member.is_root()).then(|| WireInto {
            node: pin.node,
            input: path.slot.clone(),
        })
    }

    /// `held_by`, its wire named by the slot it goes into ([`Self::wire_into`]).
    pub fn held_by_slot(&self, held_by: HeldBy<InPin<NodeId>>) -> Option<HeldBy> {
        Some(match held_by {
            HeldBy::Renderer => HeldBy::Renderer,
            HeldBy::BridgeStep { wire, hop } => HeldBy::BridgeStep {
                wire: self.wire_into(wire)?,
                hop,
            },
        })
    }

    /// The steps of the bridge of the wire into `to`, in order, each with its hop.
    pub fn bridge_steps(
        &self,
        to: InPin<NodeId>,
    ) -> impl Iterator<Item = (u8, NodeId, &HeldPlacement)> {
        (self.bridges.get(&to).into_iter().flatten())
            .filter_map(|(hop, id)| Some((*hop, *id, self.held.get(id)?)))
    }

    /// The steps of the bridges of the wires into `node`, each with the input of its wire.
    pub fn bridge_steps_into(
        &self,
        node: NodeId,
    ) -> impl Iterator<Item = (InPin<NodeId>, NodeId)> + '_ {
        let first = InPin {
            node,
            input: InputId(0),
        };
        (self.bridges.range(first..))
            .take_while(move |(wire, _)| wire.node == node)
            .flat_map(|(wire, steps)| steps.values().map(|step| (*wire, *step)))
    }

    /// The renderer it holds off its canvas: a particle scene's, while it places none of its own.
    pub fn renderer(&self) -> Option<(NodeId, &HeldPlacement)> {
        let id = self.renderer?;
        Some((id, self.held.get(&id)?))
    }

    /// What `root` - a UiNode of its canvas, or a placement it holds off it - nests in its inputs.
    fn nested_in_root(&self, root: NodeId) -> Option<&BTreeMap<SlotId, NestedPlacement>> {
        match self.node(root) {
            Some(node) => Some(node.payload.node.nested()),
            None => Some(&self.held.get(&root)?.placement.nested),
        }
    }

    /// The placement nested at `path`.
    pub fn nested_placement(&self, path: &NestedPath) -> Option<&Placement> {
        let (first, deeper) = path.inputs.split_first()?;
        let mut placement = &self
            .nested_in_root(path.root.node()?)?
            .get(first)?
            .placement;
        for input in deeper {
            placement = &placement.nested.get(input)?.placement;
        }
        Some(placement)
    }

    /// The placement `id`, nested in an input; `None` for a canvas UiNode.
    pub fn nested_placement_of(&self, id: NodeId) -> Option<&Placement> {
        self.nested_placement(&self.nested.get(&id)?.path)
    }

    /// The placements nested in the inputs of `holder` - a canvas UiNode, a placement held off the
    /// canvas, or a placement nested in turn -, by input.
    pub fn nested_in_inputs_of(
        &self,
        holder: NodeId,
    ) -> Option<&BTreeMap<SlotId, NestedPlacement>> {
        (self.nested_in_root(holder)).or_else(|| Some(&self.nested_placement_of(holder)?.nested))
    }

    /// Every UiNode, with what the projection derives of it.
    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &Node<ProjectedNode>)> {
        self.graph.nodes()
    }

    /// Adds the UiNode `id`, with what the projection derives of it, at `pos`.
    pub(super) fn add_node(&mut self, id: NodeId, node: ProjectedNode, pos: Pos2) -> Result<()> {
        self.graph
            .add_node(id, node, pos)
            .map_err(|IdInUse(id)| internal_error!("node {id} was projected twice"))
    }

    pub fn resolution_scale(&self) -> ResolutionScale {
        self.resolution_scale
    }

    /// The conversion the user chose on the wire into `to`; `None` while
    /// every part is at its default.
    pub fn conversion(&self, to: InPin<NodeId>) -> Option<&Conversion> {
        self.conversions.get(&to)
    }
}

impl PortableScene {
    /// The same scene, each asset named through `rename`.
    pub fn with_assets_renamed(mut self, rename: impl Fn(AssetId) -> AssetId) -> Self {
        self.source = self.source.map_files(|_, asset| rename(*asset));
        self
    }
}

impl Origin {
    /// The version of what the scene held when it came in: a library entry's
    /// (`LibraryEntry::version_hash`), a file's (`FileContent::origin_in`).
    pub fn version_hash(&self) -> u64 {
        match self {
            Origin::Library { version_hash, .. } | Origin::File { version_hash, .. } => {
                *version_hash
            }
        }
    }

    /// The library entry it was placed from, if it was.
    pub fn entry(&self) -> Option<&LibraryEntryId> {
        match self {
            Origin::Library { entry, .. } => Some(entry),
            Origin::File { .. } => None,
        }
    }

    /// The user's file it was imported from, if it was.
    pub fn file(&self) -> Option<&Path> {
        match self {
            Origin::File { path, .. } => Some(path),
            Origin::Library { .. } => None,
        }
    }

    /// A library entry's, at its current version.
    pub fn of_entry(entry: &LibraryEntry) -> Self {
        Origin::Library {
            entry: entry.id().clone(),
            version_hash: entry.version_hash(),
        }
    }
}

impl NewVersion {
    /// What a library entry holds.
    pub fn of_entry(entry: &LibraryEntry) -> Self {
        Self {
            origin: Origin::of_entry(entry),
            source: entry.source().clone(),
            metadata: entry.metadata().clone(),
            default_functions: default_functions_of(entry.interface()),
            imports: entry.imports().to_vec(),
        }
    }
}

/// What a user's file holds, and what it and its sidecar say of it: read off the UI thread, it
/// is a [`NewVersion`] once the library its imports resolve to is known ([`Self::version_in`]),
/// which adding it copies them from, as a library entry's.
#[derive(Clone, Debug)]
pub struct FileContent {
    path: PathBuf,
    source: CopySource<FileOnDisk>,
    metadata: EntryMetadata,
    /// `CopySource::version_hash`, worked out once: a module edit changes the version, not it
    /// (`Origin::File::source_hash`).
    source_hash: u64,
    default_functions: Vec<LibraryEntryId>,
    imports: Vec<ModulePath>,
}

impl FileContent {
    /// What the file at `path` holds, `source`, with what [`Self::declarations`] read of it.
    pub fn new(
        path: PathBuf,
        source: CopySource<FileOnDisk>,
        metadata: EntryMetadata,
        default_functions: Vec<LibraryEntryId>,
        imports: Vec<ModulePath>,
    ) -> Self {
        Self {
            path,
            source_hash: source.version_hash(),
            source,
            metadata,
            default_functions,
            imports,
        }
    }

    /// What the file at `path` holds, `source`, and what it and its sidecar declare of it, its
    /// code parsed once.
    pub fn read(path: PathBuf, source: CopySource<FileOnDisk>) -> Result<Self> {
        let (metadata, default_functions, imports) = Self::declarations(&path, &source)?;
        Ok(Self::new(
            path,
            source,
            metadata,
            default_functions,
            imports,
        ))
    }

    /// What the file at `path` holding `source` and its sidecar declare of it - its metadata,
    /// the entries its inputs place as default functions, the modules it imports - its code
    /// parsed once. Slow, an ISF's GLSL parsed for its interface: never on the UI thread.
    pub fn declarations(
        path: &Path,
        source: &CopySource<FileOnDisk>,
    ) -> Result<(EntryMetadata, Vec<LibraryEntryId>, Vec<ModulePath>)> {
        let parsed = source.parsed()?;
        let declaration = parsed
            .declaration()?
            .merged_with(read_sidecar_of(path)?.as_ref());
        // One whose declarations do not read places nothing: deriving it shows why.
        Ok((
            declaration.metadata,
            parsed.default_functions().unwrap_or_default(),
            parsed.imported_modules().unwrap_or_default(),
        ))
    }

    /// Its origin, its imports resolving to `library`'s modules: an edit to one of them is a new
    /// version of it, as of a library entry importing it.
    pub fn origin_in(&self, library: &SceneLibrary) -> Origin {
        self.origin_importing(library.version_hash_importing(self.source_hash, &self.imports))
    }

    /// Its origin just before the library batch that moved `before`'s versions
    /// ([`VersionsBefore::version_hash_importing`]).
    pub fn origin_before(&self, before: &VersionsBefore, library: &SceneLibrary) -> Origin {
        self.origin_importing(before.version_hash_importing(
            self.source_hash,
            &self.imports,
            library,
        ))
    }

    fn origin_importing(&self, version_hash: u64) -> Origin {
        Origin::File {
            path: self.path.clone(),
            version_hash,
            source_hash: self.source_hash,
        }
    }

    /// The version it is, its imports resolving to `library`'s modules.
    pub fn version_in(&self, library: &SceneLibrary) -> NewVersion {
        NewVersion {
            origin: self.origin_in(library),
            source: self.source.clone(),
            metadata: self.metadata.clone(),
            default_functions: self.default_functions.clone(),
            imports: self.imports.clone(),
        }
    }
}

/// The library entries the inputs of `interface` place as their default functions, and those
/// nested in them.
pub(super) fn default_functions_of(interface: &Interface) -> Vec<LibraryEntryId> {
    (interface.inputs.iter())
        .filter_map(|input| input.default_function.as_ref())
        .flat_map(DefaultFunction::entries)
        .cloned()
        .collect()
}
