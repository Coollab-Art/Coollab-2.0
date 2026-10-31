//! The document the user authors: its scenes, each a node graph, and their
//! translation into the UI-agnostic `UiGraph` that `compiler-frontend`
//! compiles. View state -
//! pan, zoom, selection, what the preview shows - lives in `node_graph`, not
//! here.
//!
//! The graph is private: the only way to change it is an [`Edit`], applied
//! by a command. That is what makes undo, scripting and remote control
//! complete - nothing can slip past them. See the golden rule in
//! `guidelines/editor.md`.
//!
//! Here, `Document` and its scenes; how they are projected from the Loro
//! document in `projection`, the layout of that document in `store`, the
//! edits in `edit`, what compilation reads in `translation`, a node in
//! `node`, its id in `node_id`, the library copies in `copy`, the files the
//! project uses in `asset`, a scene on its own in `scene_file`.

mod asset;
mod copy;
mod edit;
mod node;
mod node_id;
mod projection;
mod scene_file;
mod store;
#[cfg(test)]
pub(crate) mod test_support;
mod translation;

pub use asset::{ASSETS_FOLDER, Asset, AssetFile, ImageScene};
pub use copy::{IsfScene, Origin, ProjectCatalog, parse_isfs};

pub use edit::Edit;
pub use node::*;
pub use node_id::{AssetId, NodeId, NodeIdMinter, SceneId};
pub use scene_file::*;

use compiler_frontend::scene_library::{NodeDefinition, SceneLibrary};
use egui_noodle::{Graph, Node, Wire};
use loro::{ExportMode, Frontiers, LoroDoc, VersionVector};
use std::collections::{BTreeMap, BTreeSet};
use utils::{Result, ResultExt};

/// The truth is a Loro document (`store`), which merges with other peers'
/// and which undo walks back; each scene's `graph` is what it projects to,
/// in the form the canvas draws and compilation reads, with each node's
/// instance.
pub struct Document {
    loro: LoroDoc,
    scenes: BTreeMap<SceneId, Scene>,
    /// The scene each node is in.
    scene_of: BTreeMap<NodeId, SceneId>,
    /// Each node as it was last projected, to project only what changed.
    projected: BTreeMap<NodeId, serde_json::Value>,
    /// The library entries the project owns a copy of, which its nodes run.
    isfs: BTreeMap<SceneId, IsfScene>,
    /// Each copy's source parsed, by its content hash - derived, never
    /// stored: the library's own when a command copies an entry, else parsed
    /// off the UI thread when the project opens (`parse_isfs`).
    definitions: BTreeMap<u64, Result<NodeDefinition>>,
    /// The scenes showing an image file.
    images: BTreeMap<SceneId, ImageScene>,
    /// Each image's definition - derived, never stored: cheap to build, it
    /// reads no file.
    image_definitions: BTreeMap<SceneId, NodeDefinition>,
    /// The files the project's scenes use.
    assets: BTreeMap<AssetId, Asset>,
    /// What each scene, of any kind, is filed under.
    tags: BTreeMap<SceneId, BTreeSet<String>>,
    /// The scenes updated as soon as what they came from changes.
    follow_origin: BTreeSet<SceneId>,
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

/// A scene of the project the user authors, as the canvas shows it.
pub struct Scene {
    name: String,
    /// Where it sits among the scenes: listed by increasing order.
    order: f64,
    graph: Graph<GraphNode, NodeId>,
    /// Every wire the document holds in the scene, those the graph hides
    /// included - into an input its node no longer declares - so they come
    /// back with their input.
    stored_wires: BTreeSet<Wire<NodeId>>,
}

impl Scene {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Read-only. Every change goes through an [`Edit`].
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        &self.graph
    }
}

/// What a projection changed: the nodes whose state or wires changed, and the
/// scenes added, removed, renamed or reordered.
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
            isfs: BTreeMap::new(),
            definitions: BTreeMap::new(),
            images: BTreeMap::new(),
            image_definitions: BTreeMap::new(),
            assets: BTreeMap::new(),
            tags: BTreeMap::new(),
            follow_origin: BTreeSet::new(),
        }
    }

    /// What the nodes are instantiated and compiled with.
    pub fn catalog(&self) -> ProjectCatalog<'_> {
        ProjectCatalog {
            isfs: &self.isfs,
            definitions: &self.definitions,
            images: &self.images,
            image_definitions: &self.image_definitions,
        }
    }

    /// What a node running `scene` runs; `None` when it is not there, or
    /// does not load.
    pub fn definition(&self, scene: SceneId) -> Option<&NodeDefinition> {
        if let Some(definition) = self.image_definitions.get(&scene) {
            return Some(definition);
        }
        let isf = self.isfs.get(&scene)?;
        self.definitions
            .get(&isf.origin.content_hash())?
            .as_ref()
            .ok()
    }

    /// What the project holds and nothing uses, for a cleanup.
    pub fn unused(&self) -> Unused {
        let used_scenes: BTreeSet<SceneId> = self
            .nodes()
            .flat_map(|(_, node)| node.payload.scenes())
            .collect();
        let unused = |id: &SceneId| !used_scenes.contains(id);
        let is_imported_image = |image: &ImageScene| image.origin.is_none();
        let imported: Vec<SceneId> = self
            .isfs
            .iter()
            .filter(|(_, isf)| isf.origin.entry().is_none())
            .map(|(id, _)| *id)
            .chain(
                self.images
                    .iter()
                    .filter(|(_, image)| is_imported_image(image))
                    .map(|(id, _)| *id),
            )
            .filter(unused)
            .collect();
        let library: Vec<SceneId> = self
            .isfs
            .iter()
            .filter(|(_, isf)| isf.origin.entry().is_some())
            .map(|(id, _)| *id)
            .chain(
                self.images
                    .iter()
                    .filter(|(_, image)| !is_imported_image(image))
                    .map(|(id, _)| *id),
            )
            .filter(unused)
            .collect();
        let used_assets: BTreeSet<AssetId> = self
            .isfs
            .keys()
            .chain(self.images.keys())
            .filter(|id| used_scenes.contains(id))
            .flat_map(|id| self.assets_of(*id))
            .collect();
        Unused {
            imported,
            library,
            assets: self
                .assets
                .keys()
                .filter(|id| !used_assets.contains(id))
                .copied()
                .collect(),
        }
    }

    /// Whether `scene` takes the newer version of what it came from at once.
    pub fn follows_origin(&self, scene: SceneId) -> bool {
        self.follow_origin.contains(&scene)
    }

    /// The files a node running `scene` reads.
    pub fn assets_of(&self, scene: SceneId) -> Vec<AssetId> {
        match (self.images.get(&scene), self.isfs.get(&scene)) {
            (Some(image), _) => vec![image.asset],
            (None, Some(isf)) => isf.imported.values().copied().collect(),
            (None, None) => Vec::new(),
        }
    }

    /// What `scene` is filed under; none for a scene that is not there.
    pub fn tags(&self, scene: SceneId) -> Option<&BTreeSet<String>> {
        self.tags.get(&scene)
    }

    pub fn images(&self) -> impl Iterator<Item = (SceneId, &ImageScene)> {
        self.images.iter().map(|(id, image)| (*id, image))
    }

    pub fn assets(&self) -> &BTreeMap<AssetId, Asset> {
        &self.assets
    }

    pub fn asset(&self, id: AssetId) -> Option<&Asset> {
        self.assets.get(&id)
    }

    pub fn isfs(&self) -> impl Iterator<Item = (SceneId, &IsfScene)> {
        self.isfs.iter().map(|(id, copy)| (*id, copy))
    }

    /// The copy of a library entry with this content the project already
    /// holds, to share it rather than copy again.
    pub fn existing_copy(&self, origin: &Origin) -> Option<SceneId> {
        let isf = self
            .isfs
            .iter()
            .find(|(_, copy)| copy.origin == *origin)
            .map(|(id, _)| *id);
        let image = || {
            self.images
                .iter()
                .find(|(_, image)| image.origin.as_ref() == Some(origin))
                .map(|(id, _)| *id)
        };
        isf.or_else(image)
    }

    /// What the nodes running `copy` run, parsed against the project's
    /// assets - as opening the project does (`parse_isfs`).
    fn parse_definition(&mut self, copy: &IsfScene) {
        let definition = copy
            .parse(&self.assets)
            .map_err(|error| copy::unparsable(copy, error));
        self.definitions
            .insert(copy.origin.content_hash(), definition);
    }

    /// The copies the library has another version of.
    pub fn outdated_copies(&self, library: &SceneLibrary) -> BTreeSet<SceneId> {
        self.isfs
            .keys()
            .chain(self.images.keys())
            .filter(|id| self.update_in(**id, library).is_some())
            .copied()
            .collect()
    }

    pub fn scene_count(&self) -> usize {
        self.scenes.len()
    }

    /// The scenes in their order.
    pub fn scenes(&self) -> impl Iterator<Item = (SceneId, &Scene)> {
        let mut scenes: Vec<(SceneId, &Scene)> =
            self.scenes.iter().map(|(id, scene)| (*id, scene)).collect();
        scenes.sort_by(|(_, a), (_, b)| a.order.total_cmp(&b.order));
        scenes.into_iter()
    }

    pub fn scene(&self, id: SceneId) -> Option<&Scene> {
        self.scenes.get(&id)
    }

    /// The graph of the document's one scene, for a test that made one.
    #[cfg(test)]
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        assert_eq!(self.scenes.len(), 1, "the test expects one scene");
        &self.scenes.values().next().unwrap().graph
    }

    /// The scene `node` is in.
    pub fn scene_of(&self, node: NodeId) -> Option<SceneId> {
        self.scene_of.get(&node).copied()
    }

    /// The graph `node` is in.
    pub fn graph_of(&self, node: NodeId) -> Option<&Graph<GraphNode, NodeId>> {
        Some(&self.scene(self.scene_of(node)?)?.graph)
    }

    pub fn node(&self, id: NodeId) -> Option<&Node<GraphNode>> {
        self.graph_of(id)?.node(id)
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.scene_of.contains_key(&id)
    }

    /// Every node, of every scene.
    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &Node<GraphNode>)> {
        self.scenes.values().flat_map(|scene| scene.graph.nodes())
    }

    pub(crate) fn loro(&self) -> &LoroDoc {
        &self.loro
    }

    /// The document a project file holds, with its library copies parsed off
    /// the UI thread (`parse_isfs`).
    pub fn from_loro(
        loro: LoroDoc,
        definitions: BTreeMap<u64, Result<NodeDefinition>>,
    ) -> Result<Self> {
        let mut document = Self::of(loro);
        document.definitions = definitions;
        document.project()?;
        Ok(document)
    }

    /// Everything the document holds, and the version it is at.
    pub(crate) fn snapshot(&self) -> Result<(Vec<u8>, VersionVector)> {
        let snapshot = self
            .loro
            .export(ExportMode::Snapshot)
            .internal_context("could not export the document")?;
        Ok((snapshot, self.loro.oplog_vv()))
    }

    /// The changes made since `version`, and the version they bring it to.
    /// `None` when there are none.
    pub(crate) fn changes_since(
        &self,
        version: &VersionVector,
    ) -> Result<Option<(Vec<u8>, VersionVector)>> {
        let current = self.loro.oplog_vv();
        if current == *version {
            return Ok(None);
        }
        let changes = self
            .loro
            .export(ExportMode::updates(version))
            .internal_context("could not export the document's changes")?;
        Ok(Some((changes, current)))
    }

    /// Everything the document holds, as an update another peer imports.
    #[cfg(test)]
    pub(crate) fn export(&self) -> Vec<u8> {
        self.loro.export(ExportMode::all_updates()).unwrap()
    }

    /// Merges another peer's update in.
    #[cfg(test)]
    pub(crate) fn import(&mut self, update: &[u8]) -> Result<()> {
        self.loro
            .import(update)
            .internal_context("could not merge a peer's changes")?;
        self.project()?;
        Ok(())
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

    /// Where a new scene goes: after every other.
    pub(crate) fn next_scene_order(&self) -> f64 {
        self.scenes
            .values()
            .map(|scene| scene.order + 1.0)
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
            origin: None,
            content_hash: None,
            revision: 0,
        };
        Edit::AddAsset {
            id: asset_id,
            asset: asset.clone(),
        }
        .apply(&mut document)
        .unwrap();
        let image = SceneId::new().unwrap();
        Edit::AddImage {
            id: image,
            scene: ImageScene {
                name: "sunset.png".to_owned(),
                asset: asset_id,
                origin: None,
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
