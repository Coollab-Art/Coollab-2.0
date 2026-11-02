//! The document the user authors: its scenes - node graphs, and the leaves
//! their nodes run - and their translation into the UI-agnostic `UiGraph`
//! that `compiler-frontend` compiles. View state - pan, zoom, selection, what
//! the preview shows - lives in `node_graph`, not here.
//!
//! The graph is private: the only way to change it is an [`Edit`], applied
//! by a command. That is what makes undo, scripting and remote control
//! complete - nothing can slip past them. See the golden rule in
//! `guidelines/editor.md`.
//!
//! Here, `Document`; a scene of any kind in `scene`; how they are projected
//! from the Loro document in `projection`, the layout of that document in
//! `store`, the edits in `edit`, what compilation reads in `translation`, a
//! node in `node`, its id in `node_id`, what a leaf runs in `catalog`, leaves
//! brought in from elsewhere in `copy`, the files the project uses in
//! `asset`, a scene on its own in `scene_file`.

mod asset;
mod catalog;
mod conflicts;
mod copy;
mod edit;
mod node;
mod node_id;
mod person;
mod projection;
mod scene;
mod scene_file;
mod store;
#[cfg(test)]
pub(crate) mod test_support;
mod translation;

pub use asset::{ASSETS_FOLDER, Asset, AssetFile};
pub use catalog::{ProjectCatalog, SceneDefinition, derive_definitions};
pub use conflicts::{Conflict, Field};
pub use edit::Edit;
pub use node::*;
pub use node_id::{AssetId, NodeId, NodeIdMinter, SceneId};
pub use person::{Claim, Person, session_name};
pub use scene::*;
pub use scene_file::*;

use compiler_frontend::scene_library::NodeDefinition;
use egui_noodle::{Graph, Node};
use loro::{ExportMode, Frontiers, IdSpan, LoroDoc};
use std::collections::{BTreeMap, BTreeSet};
use utils::{Result, ResultExt};

/// What a commit under an origin starting with this is: off the undo
/// history, which excludes it (`command::History`).
pub const NOT_UNDOABLE: &str = "not-undoable";
const UNRECORDED: &str = "not-undoable:unrecorded";

/// The truth is a Loro document (`store`), which merges with other peers'
/// and which undo walks back; each scene is what it projects to, a graph in
/// the form the canvas draws and compilation reads, with each node's
/// instance.
pub struct Document {
    loro: LoroDoc,
    scenes: BTreeMap<SceneId, Scene>,
    /// The scene each node is in.
    scene_of: BTreeMap<NodeId, SceneId>,
    /// Each node as it was last projected, to project only what changed.
    projected: BTreeMap<NodeId, serde_json::Value>,
    /// What each leaf scene runs - derived, never stored: when its scene or
    /// one of its assets changes, or off the UI thread when the project
    /// opens (`derive_definitions`).
    definitions: BTreeMap<SceneId, SceneDefinition>,
    /// The files the project's scenes use.
    assets: BTreeMap<AssetId, Asset>,
    /// Who each session that wrote to the document is, by session.
    sessions: BTreeMap<String, Person>,
    /// Who misses which linked file: the persons, by machine, by asset.
    missing: BTreeMap<AssetId, BTreeMap<String, String>>,
    /// Who copies which linked file in for those who miss it, by asset.
    claims: BTreeMap<AssetId, Claim>,
    /// Bumped by every projection: what tells a cache of something derived
    /// from the document to derive it again.
    revision: u64,
}

/// What the project holds and nothing uses (`Document::unused`): what a
/// cleanup offers to remove.
pub struct Unused {
    /// The scenes the user imported that no node runs.
    pub imported: Vec<SceneId>,
    /// The copies of library entries no node runs.
    pub library: Vec<SceneId>,
    /// The assets no scene in use names: those of the unused scenes, and those
    /// nothing names at all.
    pub assets: Vec<AssetId>,
}

/// What a projection changed: the nodes whose state or wires changed, and the
/// graph scenes added, removed, renamed or reordered.
#[derive(Default)]
pub struct Changes {
    pub nodes: BTreeSet<NodeId>,
    pub scenes: BTreeSet<SceneId>,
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
        Self {
            loro,
            scenes: BTreeMap::new(),
            scene_of: BTreeMap::new(),
            projected: BTreeMap::new(),
            definitions: BTreeMap::new(),
            assets: BTreeMap::new(),
            sessions: BTreeMap::new(),
            missing: BTreeMap::new(),
            claims: BTreeMap::new(),
            revision: 0,
        }
    }

    /// Moves whenever the document might have changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// What the nodes are instantiated and compiled with.
    pub fn catalog(&self) -> ProjectCatalog<'_> {
        ProjectCatalog {
            definitions: &self.definitions,
        }
    }

    /// What a node running `scene` runs; `None` when it is not there, or
    /// does not load.
    pub fn definition(&self, scene: SceneId) -> Option<&NodeDefinition> {
        self.definitions.get(&scene)?.definition.as_ref().ok()
    }

    /// What the project holds and nothing uses, for a cleanup.
    pub fn unused(&self) -> Unused {
        let used_scenes: BTreeSet<SceneId> = self
            .nodes()
            .flat_map(|(_, node)| node.payload.scenes())
            .collect();
        let mut unused = Unused {
            imported: Vec::new(),
            library: Vec::new(),
            assets: Vec::new(),
        };
        let mut used_assets = BTreeSet::new();
        for (id, scene, leaf) in self.leaf_scenes() {
            if used_scenes.contains(&id) {
                used_assets.extend(leaf.assets());
            } else if scene.is_imported() {
                unused.imported.push(id);
            } else {
                unused.library.push(id);
            }
        }
        unused.assets = self
            .assets
            .keys()
            .filter(|id| !used_assets.contains(id))
            .copied()
            .collect();
        unused
    }

    /// The files a node running `scene` reads.
    pub fn assets_of(&self, scene: SceneId) -> Vec<AssetId> {
        self.scenes
            .get(&scene)
            .and_then(Scene::leaf)
            .map(Leaf::assets)
            .unwrap_or_default()
    }

    pub fn assets(&self) -> &BTreeMap<AssetId, Asset> {
        &self.assets
    }

    pub fn asset(&self, id: AssetId) -> Option<&Asset> {
        self.assets.get(&id)
    }

    /// Who the session `session` is, if it recorded it.
    pub fn person(&self, session: &str) -> Option<&Person> {
        self.sessions.get(session)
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

    /// Who misses the linked file of `asset`: the persons, by machine.
    pub fn missing_for(&self, asset: AssetId) -> Option<&BTreeMap<String, String>> {
        self.missing.get(&asset)
    }

    /// Who copies the linked file of `asset` in, if someone claimed it.
    pub fn claim(&self, asset: AssetId) -> Option<&Claim> {
        self.claims.get(&asset)
    }

    /// The scenes nodes run, which hold no graph.
    pub fn leaf_scenes(&self) -> impl Iterator<Item = (SceneId, &Scene, &Leaf)> {
        self.scenes
            .iter()
            .filter_map(|(id, scene)| Some((*id, scene, scene.leaf()?)))
    }

    /// The scenes the user brought into the project, not those placed from a
    /// library: what the Project lists. Each with what a node running it
    /// runs, sorted by name.
    pub fn imported_scenes(&self) -> Vec<(SceneId, &Scene, &NodeDefinition)> {
        let mut imported: Vec<_> = self
            .leaf_scenes()
            .filter(|(_, scene, _)| scene.is_imported())
            .filter_map(|(id, scene, _)| Some((id, scene, self.definition(id)?)))
            .collect();
        imported.sort_by_key(|(_, scene, _)| scene.name());
        imported
    }

    pub fn graph_scene_count(&self) -> usize {
        self.graph_scenes().count()
    }

    /// The node graphs, in their order.
    pub fn graph_scenes(&self) -> impl Iterator<Item = (SceneId, &Scene, &GraphScene)> {
        let mut scenes: Vec<_> = self
            .scenes
            .iter()
            .filter_map(|(id, scene)| Some((*id, scene, scene.graph_scene()?)))
            .collect();
        scenes.sort_by(|(_, _, a), (_, _, b)| a.order.total_cmp(&b.order));
        scenes.into_iter()
    }

    /// Of any kind.
    pub fn scene(&self, id: SceneId) -> Option<&Scene> {
        self.scenes.get(&id)
    }

    pub fn contains_scene(&self, id: SceneId) -> bool {
        self.scenes.contains_key(&id)
    }

    /// The graph of `scene`; `None` for a leaf, or a scene that is not there.
    pub fn scene_graph(&self, scene: SceneId) -> Option<&Graph<GraphNode, NodeId>> {
        Some(self.scenes.get(&scene)?.graph_scene()?.graph())
    }

    /// The ISF scenes, for a test.
    #[cfg(test)]
    pub fn isfs(&self) -> impl Iterator<Item = (SceneId, &Scene, &IsfLeaf)> {
        self.leaf_scenes()
            .filter_map(|(id, scene, leaf)| match leaf {
                Leaf::Isf(isf) => Some((id, scene, isf)),
                Leaf::Image(_) => None,
            })
    }

    /// The image scenes, for a test.
    #[cfg(test)]
    pub fn images(&self) -> impl Iterator<Item = (SceneId, &Scene, &ImageLeaf)> {
        self.leaf_scenes()
            .filter_map(|(id, scene, leaf)| match leaf {
                Leaf::Image(image) => Some((id, scene, image)),
                Leaf::Isf(_) => None,
            })
    }

    /// The graph of the document's one graph scene, for a test that made one.
    #[cfg(test)]
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        let mut graphs = self.graph_scenes();
        let (_, _, graph) = graphs.next().expect("the test expects one graph scene");
        assert!(graphs.next().is_none(), "the test expects one graph scene");
        graph.graph()
    }

    /// The scene `node` is in.
    pub fn scene_of(&self, node: NodeId) -> Option<SceneId> {
        self.scene_of.get(&node).copied()
    }

    /// The graph `node` is in.
    pub fn graph_of(&self, node: NodeId) -> Option<&Graph<GraphNode, NodeId>> {
        self.scene_graph(self.scene_of(node)?)
    }

    pub fn node(&self, id: NodeId) -> Option<&Node<GraphNode>> {
        self.graph_of(id)?.node(id)
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.scene_of.contains_key(&id)
    }

    /// Every node, of every scene.
    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &Node<GraphNode>)> {
        self.scenes
            .values()
            .filter_map(Scene::graph_scene)
            .flat_map(|scene| scene.graph.nodes())
    }

    pub(crate) fn loro(&self) -> &LoroDoc {
        &self.loro
    }

    /// The document a project file holds, with its leaves derived off the UI
    /// thread (`derive_definitions`).
    pub fn from_loro(
        loro: LoroDoc,
        definitions: BTreeMap<SceneId, SceneDefinition>,
    ) -> Result<Self> {
        let mut document = Self::of(loro);
        document.definitions = definitions;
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
        self.project()
    }

    /// Applies `edits`, all or none, off the undo history: what the editor
    /// does by itself, which nobody asked for - recording who this session
    /// is, following an origin, sharing which files are missing.
    pub(crate) fn apply_unrecorded(&mut self, edits: Vec<Edit>) -> Result<()> {
        if edits.is_empty() {
            return Ok(());
        }
        let before = self.loro.oplog_frontiers();
        match edits.into_iter().try_for_each(|edit| edit.apply(self)) {
            Ok(()) => {
                self.commit(Some(UNRECORDED));
                Ok(())
            }
            Err(error) => {
                self.revert_to(&before, UNRECORDED)?;
                Err(error)
            }
        }
    }

    /// Whether edits were applied since the last commit.
    pub(crate) fn has_uncommitted_edits(&self) -> bool {
        self.loro.get_pending_txn_len() > 0
    }

    /// Commits what the edits since the last commit wrote, under `origin`
    /// when they must stay off the undo stack.
    pub(crate) fn commit(&self, origin: Option<&str>) {
        if let Some(origin) = origin {
            self.loro.set_next_commit_origin(origin);
        }
        self.loro.commit();
    }

    /// Takes the document back to `version`, for a command that failed
    /// part-way, under an `origin` that keeps it off the undo stack.
    pub(crate) fn revert_to(&mut self, version: &Frontiers, origin: &str) -> Result<()> {
        self.commit(Some(origin));
        self.loro
            .revert_to(version)
            .internal_context("could not take back a command that failed")?;
        self.commit(Some(origin));
        self.project()?;
        Ok(())
    }

    /// What an undo or a redo leaves to do once Loro has run it: keep the
    /// changes of others it reverted, under an `origin` that keeps that off
    /// the undo stack, then project. `before` is the version before it.
    pub(crate) fn finish_undo(&mut self, before: &Frontiers, origin: &str) -> Result<Changes> {
        store::keep_others_changes(&self.loro, before)?;
        self.commit(Some(origin));
        self.project()
    }

    /// Where a new graph goes: after every other.
    pub(crate) fn next_scene_order(&self) -> f64 {
        self.graph_scenes()
            .map(|(_, _, scene)| scene.order + 1.0)
            .fold(0.0, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::node_graph::{SwitcherCard, SwitcherNode};
    use compiler_frontend::scene_library::NodeConfig;

    fn document() -> (Document, NodeIdMinter) {
        (Document::new(), NodeIdMinter::new().unwrap())
    }

    /// `post.fs` declares an audio input and an image one, and the compiler
    /// gives a pin to only the image - so the editor draws only the image.
    #[test]
    fn an_audio_input_declares_no_pin() {
        let (mut document, mut minter) = document();
        let post = place(&mut document, &mut minter, "post.fs");
        let pins = document.node(post).unwrap().payload.input_pins();
        let names: Vec<&str> = pins.iter().map(|pin| pin.name()).collect();
        assert_eq!(names, vec!["inputImage"]);
    }

    /// The pin set follows what the user authored, not what the definition
    /// declares: a switcher's transition brings its own pins with it, and the
    /// editor has only the instance to learn that from.
    #[test]
    fn setting_a_transition_adds_the_pins_it_drives() {
        let (mut document, mut minter) = document();
        let id = minter.mint();
        let pins_of = |document: &Document| {
            document
                .node(id)
                .unwrap()
                .payload
                .input_pins()
                .iter()
                .map(|pin| pin.name().to_owned())
                .collect::<Vec<_>>()
        };

        let mut switcher = SwitcherNode::new();
        switcher
            .cards
            .push(SwitcherCard::new(copy(&mut document, "generator.fs"), 0));
        Edit::AddNode {
            id,
            scene: scene(&mut document),
            authored: AuthoredNode::Switcher(switcher.clone()),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        let without = pins_of(&document);

        switcher.transition = Some(copy(&mut document, "crossfade.fs"));
        Edit::SetAuthored {
            id,
            authored: AuthoredNode::Switcher(switcher),
        }
        .apply(&mut document)
        .unwrap();
        let with = pins_of(&document);

        assert!(with.len() > without.len());
        for pin in without {
            assert!(with.contains(&pin), "{pin} was lost");
        }
    }

    #[test]
    fn a_wire_translates_to_the_input_it_was_drawn_against() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        let (ui_graph, _) = document.to_ui_graph(post).unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
        assert_eq!(ui_graph.root, ui_graph.connections[0].to);
    }

    /// The bug the positional translation had: editing a shader so its inputs
    /// change position must leave every wire on the input it was drawn against.
    #[test]
    fn reordering_a_shaders_inputs_leaves_wires_on_their_input() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        update_copy(&mut document, "float_then_image.fs", POST_PROCESS_REORDERED);

        let (ui_graph, _) = document.to_ui_graph(post).unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
    }

    /// Hidden rather than rewired to whatever input took its place, and kept:
    /// putting the input back brings the wire back.
    #[test]
    fn a_wire_into_an_input_the_shader_lost_is_hidden_until_it_comes_back() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "amount"));

        // `amount` is gone, `inputImage` sits where it used to be.
        update_copy(
            &mut document,
            "float_then_image.fs",
            POST_PROCESS_WITH_AUDIO,
        );

        assert!(document.graph().wires().is_empty());
        let (ui_graph, _) = document.to_ui_graph(post).unwrap();
        assert!(ui_graph.connections.is_empty());

        update_copy(
            &mut document,
            "float_then_image.fs",
            POST_PROCESS_WITH_FLOAT,
        );
        assert_eq!(document.graph().wires().len(), 1);
    }

    /// A project runs its own copies: its library file gone, the nodes it
    /// placed keep their pins and their wires.
    #[test]
    fn a_node_outlives_its_library_file() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        assert_eq!(document.graph().wires().len(), 1);
        assert!(!document.node(post).unwrap().payload.input_pins().is_empty());
    }

    /// Two instances of one definition must not share a variable-ID scope.
    #[test]
    fn each_placed_node_gets_its_own_instance_label() {
        let (mut document, mut minter) = document();
        place(&mut document, &mut minter, "generator.fs");
        let second = place(&mut document, &mut minter, "generator.fs");

        let (ui_graph, _) = document.to_ui_graph(second).unwrap();
        assert_ne!(
            ui_graph.nodes[0].instance_label,
            ui_graph.nodes[1].instance_label
        );
    }

    /// A switcher reaches the compiler like any other node, carrying the
    /// scenes and transition the user authored on it.
    #[test]
    fn a_switcher_translates_with_its_scenes_and_transition() {
        let (mut document, mut minter) = document();
        let id = minter.mint();
        let (generator, crossfade) = (
            copy(&mut document, "generator.fs"),
            copy(&mut document, "crossfade.fs"),
        );
        let mut switcher = SwitcherNode::new();
        switcher.cards.push(SwitcherCard::new(generator, 0));
        switcher.transition = Some(crossfade);
        Edit::AddNode {
            id,
            scene: scene(&mut document),
            authored: AuthoredNode::Switcher(switcher),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();

        let (ui_graph, _) = document.to_ui_graph(id).unwrap();
        assert_eq!(
            ui_graph.nodes[0].config,
            NodeConfig::Switcher {
                scenes: vec![generator],
                transition: Some(crossfade),
            }
        );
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

    /// Two sessions must never mint the same id, or a document merged from
    /// both - or a peer's edit - would address the wrong node.
    #[test]
    fn two_minters_never_agree() {
        let (mut first, mut second) = (NodeIdMinter::new().unwrap(), NodeIdMinter::new().unwrap());
        assert_ne!(first.mint(), second.mint());
    }

    /// An image is a scene a node runs, outputting the image its file holds;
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
        let image = SceneId::new().unwrap();
        Edit::AddLeaf {
            id: image,
            scene: LeafScene {
                name: "sunset.png".to_owned(),
                origin: None,
                leaf: Leaf::Image(ImageLeaf { asset: asset_id }),
            },
        }
        .apply(&mut document)
        .unwrap();
        let id = minter.mint();
        Edit::AddNode {
            id,
            scene: scene(&mut document),
            authored: AuthoredNode::Scene(SceneNode { scene: image }),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        assert!(document.node(id).unwrap().payload.image_output().is_some());

        let key = document.compilation_payload_key();
        Edit::UpdateAsset {
            id: asset_id,
            asset: Asset {
                revision: 1,
                ..asset
            },
        }
        .apply(&mut document)
        .unwrap();
        assert_ne!(document.compilation_payload_key(), key);
    }
}
