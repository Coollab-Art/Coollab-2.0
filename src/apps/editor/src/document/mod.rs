//! The document the user authors: the node graph, and its translation into
//! the UI-agnostic `UiGraph` that `compiler-frontend` compiles. View state -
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

mod edit;
mod node;
mod node_id;
mod store;
#[cfg(test)]
pub(crate) mod test_support;

pub use edit::Edit;
pub use node::*;
pub use node_id::{NodeId, NodeIdMinter};

use compiler_frontend::nodeslib::NodesLibrary;
use compiler_frontend::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use egui_noodle::{Graph, Wire};
use loro::{ExportMode, Frontiers, LoroDoc, VersionVector};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// The truth is a Loro document (`store`), which merges with other peers'
/// and which undo walks back; `graph` is what it projects to, in the form the
/// canvas draws and compilation reads, with each node's instance.
pub struct Document {
    loro: LoroDoc,
    graph: Graph<GraphNode, NodeId>,
    /// Each node as it was last projected, to project only what changed.
    projected: BTreeMap<NodeId, serde_json::Value>,
    /// The nodes an edit built, instance included, for the projection to
    /// take rather than leave uninstantiated until the next reconcile.
    built: BTreeMap<NodeId, GraphNode>,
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
            graph: Graph::new(),
            projected: BTreeMap::new(),
            built: BTreeMap::new(),
        }
    }

    /// Read-only. Every change goes through an [`Edit`].
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        &self.graph
    }

    pub(crate) fn loro(&self) -> &LoroDoc {
        &self.loro
    }

    /// The document a project file holds.
    pub fn from_loro(loro: LoroDoc) -> Result<Self> {
        let mut document = Self::of(loro);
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
    /// Returns the nodes it touched.
    pub(crate) fn finish_undo(
        &mut self,
        before: &Frontiers,
        origin: &str,
    ) -> Result<BTreeSet<NodeId>> {
        store::keep_others_changes(&self.loro, before)?;
        self.commit(Some(origin));
        self.project()
    }

    /// Brings `graph` in line with the Loro document, changing only what
    /// differs so its revisions only move for a real change. A node whose
    /// authored part changed loses its instance, unless an edit built it -
    /// `reconcile_with_library` instantiates the rest. Returns the nodes
    /// whose state changed or whose wires did.
    fn project(&mut self) -> Result<BTreeSet<NodeId>> {
        let mut touched = BTreeSet::new();
        let mut built = std::mem::take(&mut self.built);
        let stored = store::nodes(&self.loro)?;

        let gone: Vec<NodeId> = self
            .graph
            .nodes()
            .map(|(id, _)| id)
            .filter(|id| !stored.contains_key(id))
            .collect();
        for id in gone {
            self.graph.remove_node(id);
            self.projected.remove(&id);
        }

        for (id, raw) in stored {
            if self.projected.get(&id) == Some(&raw) {
                continue;
            }
            touched.insert(id);
            let node = store::parse_node(raw.clone())?;
            self.projected.insert(id, raw);
            let instance = match built.remove(&id) {
                Some(built) if built.authored == node.authored => built.instance,
                _ => None,
            };
            match self.graph.node_mut(id) {
                Some(existing) => {
                    if existing.payload.authored != node.authored {
                        existing.payload.authored = node.authored;
                        existing.payload.instance = instance;
                    }
                    existing.payload.pin_values = node.pin_values;
                    if existing.pos != node.pos {
                        self.graph.set_pos(id, node.pos);
                    }
                }
                None => {
                    let payload = GraphNode {
                        authored: node.authored,
                        pin_values: node.pin_values,
                        instance,
                    };
                    self.graph
                        .add_node(id, payload, node.pos)
                        .map_err(|_| internal_error!("node {id} was projected twice"))?;
                }
            }
        }

        touched.extend(self.project_wires()?);
        Ok(touched)
    }

    /// Shows the wires the document holds, less those whose nodes are gone
    /// (one deleted by a teammate while another wired it) and those into an
    /// input the node no longer declares - kept in the document, so they
    /// come back with their input. A node not instantiated yet keeps its
    /// wires: nothing is known about its inputs. Returns the nodes at the
    /// ends of the wires that changed.
    fn project_wires(&mut self) -> Result<BTreeSet<NodeId>> {
        let shown: BTreeSet<Wire<NodeId>> = store::wires(&self.loro)?
            .into_iter()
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
        for (id, node) in self.graph.nodes() {
            id.hash(&mut hasher);
            node.payload.authored().hash(&mut hasher);
        }
        hasher.finish()
    }

    /// The graph upstream of `root`, in the UI-agnostic form `compiler-frontend`
    /// compiles.
    /// Also the node each `UiNodeIndex` stands for, so an error the build
    /// attaches to an index (`AtNode`) finds its node again.
    pub fn to_ui_graph(&self, root: NodeId) -> Result<(UiGraph, Vec<NodeId>)> {
        // Node ids are sparse; `UiGraph` wants dense indices. `ids[index]` is
        // the node at `UiNodeIndex(index)`, whatever order `nodes()` yields.
        let ids: Vec<NodeId> = self.graph.nodes().map(|(id, _)| id).collect();
        let indices: std::collections::BTreeMap<NodeId, UiNodeIndex> = ids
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

        let ui_nodes = self
            .graph
            .nodes()
            .map(|(id, node)| {
                let definition = node.payload.definition();
                UiNode {
                    instance_label: instance_label(&definition, id),
                    definition,
                    config: node.payload.config(),
                }
            })
            .collect();

        let mut connections = Vec::new();
        for wire in self.graph.wires() {
            let Some(node) = self.graph.node(wire.to.node) else {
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

    /// Rebuilds every node's instance against the library, then shows again
    /// exactly the wires that have an input to plug into: an input renamed
    /// or deleted while the graph was open hides its wire, which stays in the
    /// document and comes back with the input. A node whose definition is
    /// *missing* altogether keeps them all: that is a shader mid-reload or
    /// failing to parse.
    ///
    /// Writes nothing to the document: a library reload is not something the
    /// user did. Run it after a reload and after undo/redo alike, since both
    /// hand back nodes not instantiated yet.
    pub fn reconcile_with_library(&mut self, library: &NodesLibrary) -> Result<()> {
        let ids: Vec<NodeId> = self.graph.nodes().map(|(id, _)| id).collect();
        for id in ids {
            if let Some(node) = self.graph.node_mut(id) {
                node.payload.reinstantiate(library, id);
            }
        }
        self.project_wires()?;
        Ok(())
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
        let pins = document.graph().node(post).unwrap().payload.input_pins();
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
                .graph()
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
            .push(SwitcherCard::new(def_id("generator.fs"), 0));
        Edit::AddNode {
            id,
            payload: GraphNode::new(&library(), AuthoredNode::Switcher(switcher.clone()), id),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        let without = pins_of(&document);

        switcher.transition = Some(def_id("crossfade.fs"));
        Edit::SetPayload {
            id,
            payload: GraphNode::new(&library(), AuthoredNode::Switcher(switcher), id),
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
        let mut library = library();
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_REORDERED.into(),
            )
            .unwrap();
        document.reconcile_with_library(&library).unwrap();

        let (ui_graph, _) = document.to_ui_graph(post).unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
    }

    /// Hidden rather than rewired to whatever input took its place, and kept:
    /// putting the input back brings the wire back.
    #[test]
    fn a_wire_into_an_input_the_shader_lost_is_hidden_until_it_comes_back() {
        let mut library = library();
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "amount"));

        // `amount` is gone, `inputImage` sits where it used to be.
        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_WITH_AUDIO.into(),
            )
            .unwrap();
        document.reconcile_with_library(&library).unwrap();

        assert!(document.graph().wires().is_empty());
        let (ui_graph, _) = document.to_ui_graph(post).unwrap();
        assert!(ui_graph.connections.is_empty());

        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_WITH_FLOAT.into(),
            )
            .unwrap();
        document.reconcile_with_library(&library).unwrap();
        assert_eq!(document.graph().wires().len(), 1);
    }

    /// A shader that fails to parse mid-edit vanishes from the library for a
    /// moment; the user's wires must not vanish with it.
    #[test]
    fn wires_survive_a_definition_going_missing() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        document
            .reconcile_with_library(&NodesLibrary::new("nodes"))
            .unwrap();

        assert_eq!(document.graph().wires().len(), 1);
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
        let mut switcher = SwitcherNode::new();
        switcher
            .cards
            .push(SwitcherCard::new(def_id("generator.fs"), 0));
        switcher.transition = Some(def_id("crossfade.fs"));
        Edit::AddNode {
            id,
            payload: GraphNode::new(&library(), AuthoredNode::Switcher(switcher), id),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();

        let (ui_graph, _) = document.to_ui_graph(id).unwrap();
        assert_eq!(
            ui_graph.nodes[0].config,
            NodeConfig::Switcher {
                scenes: vec![def_id("generator.fs")],
                transition: Some(def_id("crossfade.fs")),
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
