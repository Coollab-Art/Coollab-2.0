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
//! Here, `Document` and how its graph is projected from the Loro document;
//! the layout of that document in `store`, the edits in `edit`, a node in
//! `node`, its id in `node_id`.

mod copy;
mod edit;
mod node;
mod node_id;
mod scene_file;
mod store;
#[cfg(test)]
pub(crate) mod test_support;

pub use copy::{LibraryCopy, Origin, ProjectCatalog};

/// Every library copy `loro` holds, parsed: what opening a project does off
/// the UI thread. A copy that does not parse any more is kept as its error,
/// shown on the nodes using it.
pub fn parse_copies(
    loro: &LoroDoc,
    roots: &[(Library, PathBuf)],
) -> Result<BTreeMap<u64, Result<NodeDefinition>>> {
    let (_, copies) = store::scenes(loro)?;
    Ok(copies
        .values()
        .map(|copy| {
            let parsed = copy
                .parse(roots)
                .map_err(|error| copy::unparsable(copy, error));
            (copy.origin.content_hash, parsed)
        })
        .collect())
}
pub use edit::Edit;
pub use node::*;
pub use node_id::{NodeId, NodeIdMinter, SceneId};
pub use scene_file::*;

use compiler_frontend::nodeslib::{Library, NodeDefinition};
use compiler_frontend::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use egui_noodle::{Graph, Node, Wire};
use loro::{ExportMode, Frontiers, LoroDoc, VersionVector};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use utils::{OptionExt, Result, ResultExt, internal_error};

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
    copies: BTreeMap<SceneId, LibraryCopy>,
    /// Each copy's source parsed, by its content hash - derived, never
    /// stored: from the library when it holds the same content, else parsed
    /// off the UI thread (`Document::from_loro`).
    definitions: BTreeMap<u64, Result<NodeDefinition>>,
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
            copies: BTreeMap::new(),
            definitions: BTreeMap::new(),
        }
    }

    /// What the nodes are instantiated and compiled with.
    pub fn catalog(&self) -> ProjectCatalog<'_> {
        ProjectCatalog {
            copies: &self.copies,
            definitions: &self.definitions,
        }
    }

    pub fn copies(&self) -> impl Iterator<Item = (SceneId, &LibraryCopy)> {
        self.copies.iter().map(|(id, copy)| (*id, copy))
    }

    /// The copy of a library entry with this content the project already
    /// holds, to share it rather than copy again.
    pub fn copy_of(&self, origin: &Origin) -> Option<SceneId> {
        self.copies
            .iter()
            .find(|(_, copy)| copy.origin == *origin)
            .map(|(id, _)| *id)
    }

    fn learn_definition(&mut self, copy: &LibraryCopy, definition: NodeDefinition) {
        self.definitions
            .insert(copy.origin.content_hash, Ok(definition));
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
    /// the UI thread (`parse_copies`).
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

    /// Brings the scenes' graphs in line with the Loro document, changing only
    /// what differs so their revisions only move for a real change. A node
    /// whose authored part or copy changed is instantiated again from the
    /// project's copies.
    fn project(&mut self) -> Result<Changes> {
        let mut changes = Changes::default();
        let (stored, stored_copies) = store::scenes(&self.loro)?;
        let changed_copies: BTreeSet<SceneId> = stored_copies
            .iter()
            .filter(|(id, copy)| self.copies.get(id) != Some(copy))
            .map(|(id, _)| *id)
            .chain(
                self.copies
                    .keys()
                    .filter(|id| !stored_copies.contains_key(id))
                    .copied(),
            )
            .collect();
        self.copies = stored_copies;

        let gone: Vec<SceneId> = self
            .scenes
            .keys()
            .copied()
            .filter(|id| !stored.contains_key(id))
            .collect();
        for id in gone {
            if let Some(scene) = self.scenes.remove(&id) {
                for (node, _) in scene.graph.nodes() {
                    self.forget_node(node, id);
                }
            }
            changes.scenes.insert(id);
        }
        // A node now in another scene leaves the one it was in first.
        for (scene_id, scene) in &stored {
            for node in scene.nodes.keys() {
                if let Some(previous) = self.scene_of(*node)
                    && previous != *scene_id
                {
                    if let Some(previous_scene) = self.scenes.get_mut(&previous) {
                        previous_scene.graph.remove_node(*node);
                    }
                    self.forget_node(*node, previous);
                }
            }
        }

        for (id, stored_scene) in stored {
            let scene = self.scenes.entry(id).or_insert_with(|| {
                changes.scenes.insert(id);
                Scene {
                    name: stored_scene.name.clone(),
                    order: stored_scene.order,
                    graph: Graph::new(),
                    stored_wires: BTreeSet::new(),
                }
            });
            if scene.name != stored_scene.name || scene.order != stored_scene.order {
                scene.name = stored_scene.name;
                scene.order = stored_scene.order;
                changes.scenes.insert(id);
            }
            let gone: Vec<NodeId> = scene
                .graph
                .nodes()
                .map(|(node, _)| node)
                .filter(|node| !stored_scene.nodes.contains_key(node))
                .collect();
            for node in gone {
                scene.graph.remove_node(node);
                self.projected.remove(&node);
                self.scene_of.remove(&node);
            }
            for (node_id, raw) in stored_scene.nodes {
                if self.projected.get(&node_id) == Some(&raw) {
                    continue;
                }
                changes.nodes.insert(node_id);
                let node = store::parse_node(raw.clone())?;
                self.projected.insert(node_id, raw);
                self.scene_of.insert(node_id, id);
                match scene.graph.node_mut(node_id) {
                    Some(existing) => {
                        if existing.payload.authored != node.authored {
                            existing.payload.authored = node.authored;
                            existing.payload.instance = None;
                        }
                        existing.payload.pin_values = node.pin_values;
                        if existing.pos != node.pos {
                            scene.graph.set_pos(node_id, node.pos);
                        }
                    }
                    None => {
                        let payload = GraphNode::uninstantiated(node.authored, node.pin_values);
                        scene
                            .graph
                            .add_node(node_id, payload, node.pos)
                            .map_err(|_| internal_error!("node {node_id} was projected twice"))?;
                    }
                }
            }
            // Instantiated from the project's copies: a node the document
            // brought or changed, and a node whose copy changed - an update
            // from the library.
            let catalog = ProjectCatalog {
                copies: &self.copies,
                definitions: &self.definitions,
            };
            for (id, node) in scene.graph.nodes_mut() {
                let copy_changed = node
                    .payload
                    .scenes()
                    .iter()
                    .any(|scene| changed_copies.contains(scene));
                if node.payload.instance.is_none() || copy_changed {
                    node.payload.reinstantiate(&catalog, id);
                    changes.nodes.insert(id);
                }
            }
            scene.stored_wires = stored_scene.wires;
            changes.nodes.extend(scene.project_wires()?);
        }
        Ok(changes)
    }

    fn forget_node(&mut self, node: NodeId, scene: SceneId) {
        self.projected.remove(&node);
        if self.scene_of.get(&node) == Some(&scene) {
            self.scene_of.remove(&node);
        }
    }

    /// Where a new scene goes: after every other.
    pub(crate) fn next_scene_order(&self) -> f64 {
        self.scenes
            .values()
            .map(|scene| scene.order + 1.0)
            .fold(0.0, f64::max)
    }

    /// What the compiled graph depends on in the nodes' *payloads*, which
    /// `Graph` cannot track for us: it hands out `&mut` to a payload it knows
    /// nothing about.
    ///
    /// A hash rather than a revision counter because it must cover *less* than
    /// every node edit: what was authored, not the pin values, which are
    /// blackboard variables the runtime reads - changing one must not
    /// recompile, or switching a switcher's scene would build a fresh
    /// `OpSwitcher` and discard the crossfade it had just started.
    pub fn compilation_payload_key(&self) -> u64 {
        // A within-session comparison, never stored, so a hasher that is not
        // stable across Rust versions is fine here - unlike `VariableId`'s.
        let mut hasher = std::hash::DefaultHasher::new();
        for (id, node) in self.nodes() {
            id.hash(&mut hasher);
            node.payload.authored().hash(&mut hasher);
        }
        // What the nodes run.
        for (id, copy) in &self.copies {
            id.hash(&mut hasher);
            copy.origin.content_hash.hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Changes whenever a wire or a node is added or removed in any scene.
    pub fn topology_key(&self) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        for (id, scene) in &self.scenes {
            id.hash(&mut hasher);
            scene.graph.topology_revision().hash(&mut hasher);
        }
        hasher.finish()
    }

    /// The graph upstream of `root`, in the UI-agnostic form `compiler-frontend`
    /// compiles.
    /// Also the node each `UiNodeIndex` stands for, so an error the build
    /// attaches to an index (`AtNode`) finds its node again.
    pub fn to_ui_graph(&self, root: NodeId) -> Result<(UiGraph<SceneId>, Vec<NodeId>)> {
        let graph = self
            .graph_of(root)
            .with_internal_context(|| format!("compiling node {root}, which is in no scene"))?;
        // Node ids are sparse; `UiGraph` wants dense indices. `ids[index]` is
        // the node at `UiNodeIndex(index)`, whatever order `nodes()` yields.
        let ids: Vec<NodeId> = graph.nodes().map(|(id, _)| id).collect();
        let indices: BTreeMap<NodeId, UiNodeIndex> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, UiNodeIndex(index)))
            .collect();
        let index_of = |id: NodeId| {
            indices
                .get(&id)
                .copied()
                .internal_context("a wire refers to a node that is not in the graph")
        };

        let ui_nodes = graph
            .nodes()
            .map(|(_, node)| UiNode {
                instance_label: node.payload.instance_label().to_owned(),
                config: node.payload.config(),
            })
            .collect();

        let mut connections = Vec::new();
        for wire in graph.wires() {
            let Some(node) = graph.node(wire.to.node) else {
                continue;
            };
            // A pin's id is the hash of its name, so the wire finds its input
            // whatever position the shader now declares it at.
            let Some(pin) = node.payload.input_pin(wire.to.input) else {
                continue; // Not instantiated: no input is known yet.
            };
            connections.push(UiConnection {
                from: index_of(wire.from.node)?,
                to: index_of(wire.to.node)?,
                to_input: pin.name().to_owned(),
            });
        }

        Ok((
            UiGraph {
                nodes: ui_nodes,
                connections,
                root: index_of(root)?,
            },
            ids,
        ))
    }
}

impl Scene {
    /// Shows the wires the document holds, less those whose nodes are gone
    /// (one deleted by a teammate while another wired it) and those into an
    /// input the node no longer declares. A node not instantiated yet keeps
    /// its wires: nothing is known about its inputs. Returns the nodes at the
    /// ends of the wires that changed.
    fn project_wires(&mut self) -> Result<BTreeSet<NodeId>> {
        let shown: BTreeSet<Wire<NodeId>> = self
            .stored_wires
            .iter()
            .copied()
            .filter(|wire| {
                let Some(to) = self.graph.node(wire.to.node) else {
                    return false;
                };
                self.graph.contains(wire.from.node)
                    && (to.payload.instance.is_none()
                        || to.payload.input_pin(wire.to.input).is_some())
            })
            .collect();
        let current: BTreeSet<Wire<NodeId>> = self.graph.wires().iter().copied().collect();
        let mut touched = BTreeSet::new();
        for wire in current.difference(&shown) {
            self.graph.disconnect(*wire);
            touched.extend([wire.from.node, wire.to.node]);
        }
        for wire in shown.difference(&current) {
            self.graph
                .connect(*wire)
                .map_err(|_| internal_error!("a wire was projected onto a missing node"))?;
            touched.extend([wire.from.node, wire.to.node]);
        }
        Ok(touched)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::node_graph::{SwitcherCard, SwitcherNode};
    use compiler_frontend::nodeslib::NodeConfig;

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
}
