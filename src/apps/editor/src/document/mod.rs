//! The document the user authors: the node graph, and its translation into
//! the UI-agnostic `UiGraph` that `compiler-frontend` compiles. View state -
//! pan, zoom, selection, what the preview shows - lives in `node_graph`, not
//! here.
//!
//! The graph is private: the only way to change it is an [`Edit`], applied
//! by a command. That is what makes undo, scripting and remote control
//! complete - nothing can slip past them. See the golden rule in
//! `guidelines/editor.md`.

mod edit;

pub use edit::Edit;

use compiler::pin::{InputPinView, OutputPinSpec};
use compiler_frontend::nodeslib::{
    NodeConfig, NodeDefinitionId, NodesLibrary, switcher_definition_id,
};
use compiler_frontend::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use egui_noodle::{Graph, InputId, OutputId, Wire};
use runtime::operations::prelude::DataType;
use std::hash::{Hash, Hasher};
use utils::{Error, Result};

use crate::node_graph::SwitcherNode;

/// Identifies a node for as long as the document exists, across saves and
/// across peers: `site` is drawn at random once per session, `counter` counts
/// up within it, so two sessions - or two people - can never mint the same
/// id. Never recycled. Minted by [`NodeIdMinter`], never by the graph. See
/// `2-Node and Wire Identity.md` in `egui-noodle` for why identity is the
/// application's.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub struct NodeId {
    site: u64,
    counter: u64,
}

impl std::fmt::Display for NodeId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:x}:{}", self.site, self.counter)
    }
}

/// Where this session's node ids come from. Session state, not document
/// state: the random `site` is what keeps ids unique across sessions, so the
/// counter can start over every time.
pub struct NodeIdMinter {
    site: u64,
    next_counter: u64,
}

impl NodeIdMinter {
    pub fn new() -> Result<Self> {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).map_err(|error| {
            format!("could not draw a random session id for node identities: {error}")
        })?;
        Ok(Self {
            site: u64::from_le_bytes(bytes),
            next_counter: 0,
        })
    }

    pub fn mint(&mut self) -> NodeId {
        let id = NodeId {
            site: self.site,
            counter: self.next_counter,
        };
        self.next_counter += 1;
        id
    }
}

pub struct Document {
    graph: Graph<GraphNode, NodeId>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self {
            graph: Graph::new(),
        }
    }

    /// Read-only. Every change goes through an [`Edit`].
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        &self.graph
    }

    /// What the compiled graph depends on in the nodes' *payloads*, which
    /// `Graph` cannot track for us: it hands out `&mut` to a payload it knows
    /// nothing about.
    ///
    /// A hash rather than a revision counter because it must cover *less* than
    /// every payload edit: a switcher's live scene is a blackboard variable the
    /// runtime reads, so switching scenes must not recompile - that would build
    /// a fresh `OpSwitcher` and discard the crossfade it had just started,
    /// making the transition invisible. See [[Variable]] for why the live scene
    /// sits in the payload at all.
    pub fn compilation_payload_key(&self) -> u64 {
        // A within-session comparison, never stored, so a hasher that is not
        // stable across Rust versions is fine here - unlike `VariableId`'s.
        let mut hasher = std::hash::DefaultHasher::new();
        for (id, node) in self.graph.nodes() {
            id.hash(&mut hasher);
            match &node.payload {
                GraphNode::Classical(classical) => classical.definition.hash(&mut hasher),
                GraphNode::Switcher(switcher) => {
                    for card in &switcher.cards {
                        card.definition.hash(&mut hasher);
                    }
                    switcher.transition.hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }

    /// The graph upstream of `root`, in the UI-agnostic form `compiler-frontend`
    /// compiles.
    pub fn to_ui_graph(&self, library: &NodesLibrary, root: NodeId) -> Result<UiGraph> {
        // Node ids are sparse; `UiGraph` wants dense indices.
        let indices: std::collections::BTreeMap<NodeId, UiNodeIndex> = self
            .graph
            .nodes()
            .enumerate()
            .map(|(index, (id, _))| (id, UiNodeIndex(index)))
            .collect();
        let index_of = |id: NodeId| {
            indices
                .get(&id)
                .copied()
                .ok_or_else(|| Error::from("a wire refers to a node that is not in the graph"))
        };

        let ui_nodes = self
            .graph
            .nodes()
            .map(|(id, node)| match &node.payload {
                GraphNode::Classical(classical) => UiNode {
                    definition: classical.definition.clone(),
                    instance_label: instance_label(&classical.definition, id),
                    config: NodeConfig::Plain,
                },
                GraphNode::Switcher(switcher) => UiNode {
                    definition: switcher_definition_id(),
                    instance_label: instance_label(&switcher_definition_id(), id),
                    config: NodeConfig::Switcher {
                        scenes: switcher.scenes(),
                        transition: switcher.transition.clone(),
                    },
                },
            })
            .collect();

        let mut connections = Vec::new();
        for wire in self.graph.wires() {
            let Some(node) = self.graph.node(wire.to.node) else {
                continue;
            };
            // A pin's id is the hash of its name, so the wire finds its input
            // whatever position the shader now declares it at.
            let pins = input_pins_of(library, &definition_of(&node.payload));
            let Some(pin) = pins
                .iter()
                .find(|pin| input_id(pin.name()) == wire.to.input)
            else {
                continue; // The input is gone; `prune_stale_wires` removes the wire.
            };
            connections.push(UiConnection {
                from: index_of(wire.from.node)?,
                to: index_of(wire.to.node)?,
                to_input: pin.name().to_owned(),
            });
        }

        Ok(UiGraph {
            nodes: ui_nodes,
            connections,
            root: index_of(root)?,
        })
    }

    /// Removes wires into inputs their shader no longer declares - an input
    /// renamed or deleted while the graph was open. Left alone while a
    /// definition is *missing* altogether: that is a shader mid-reload or
    /// failing to parse, and the user's wires must survive it.
    ///
    /// A repair, not an edit: a library reload is not something the user did,
    /// so it never lands on the undo stack. Run it after a reload and after
    /// undo/redo alike, since redoing a wire into an input the shader has
    /// since lost recreates it.
    pub fn prune_stale_wires(&mut self, library: &NodesLibrary) {
        let stale: Vec<Wire<NodeId>> = self
            .graph
            .wires()
            .iter()
            .copied()
            .filter(|wire| {
                let Some(node) = self.graph.node(wire.to.node) else {
                    return false;
                };
                let definition = definition_of(&node.payload);
                if library.find(&definition).is_none() {
                    return false;
                }
                !input_pins_of(library, &definition)
                    .iter()
                    .any(|pin| input_id(pin.name()) == wire.to.input)
            })
            .collect();
        for wire in stale {
            tracing::warn!(
                "removing a wire into an input that {} no longer declares",
                wire.to.node
            );
            self.graph.disconnect(wire);
        }
    }
}

#[derive(Clone, Debug)]
pub enum GraphNode {
    /// An ISF node resolved by `NodeDefinitionId` against the `NodesLibrary`.
    Classical(ClassicalNode),
    /// A row of scene cards. The user clicks one to make it active, and the
    /// switcher crossfades to it. See [[Image Switcher (Launchpad Node)]].
    Switcher(SwitcherNode),
    // Future: Gradient, ImagePreview, ScriptBlock, ...
}

#[derive(Clone, Debug)]
pub struct ClassicalNode {
    pub definition: NodeDefinitionId,
}

/// A pin is identified by nothing but its name, so its id is a stable hash of
/// that: reordering a shader's inputs moves no wires, and the hash is FNV-1a,
/// as `VariableId` uses, so it is the same across Rust versions and across a
/// save and a load. Renaming a pin does break its wires - there is no
/// information to do better with. See `176-ISF Pin Identity.md`.
pub fn input_id(name: &str) -> InputId {
    InputId(utils::stable_hash(name))
}

/// An output pin's id, by the same rule as [`input_id`].
pub fn output_id(name: &str) -> OutputId {
    OutputId(utils::stable_hash(name))
}

/// What placing `definition` puts in the graph. The one place the mapping
/// lives: a node whose definition says it needs structural state authored
/// needs a payload that can hold it, and a command that built `Classical`
/// regardless would give a switcher a payload that can never carry cards.
pub fn new_payload(library: &NodesLibrary, definition: &NodeDefinitionId) -> Result<GraphNode> {
    let config = library
        .find(definition)
        .ok_or_else(|| Error::from(format!("no node named {} in the library", definition.name)))?
        .default_config
        .clone();
    Ok(match config {
        NodeConfig::Plain => GraphNode::Classical(ClassicalNode {
            definition: definition.clone(),
        }),
        NodeConfig::Switcher { .. } => GraphNode::Switcher(SwitcherNode::new()),
    })
}

/// The definition a placed node's pins come from - a switcher's are the
/// builtin's, like any other node's are its own.
pub fn definition_of(node: &GraphNode) -> NodeDefinitionId {
    match node {
        GraphNode::Classical(classical) => classical.definition.clone(),
        GraphNode::Switcher(_) => switcher_definition_id(),
    }
}

/// The pins to draw and wire: the definition's own, exactly as the compiler
/// declares them. Empty when the definition is *missing* - a shader mid-reload
/// or failing to parse - which is why callers must read "no pins" as "nothing
/// known yet" rather than "this node takes nothing".
pub fn input_pins_of<'a>(
    library: &'a NodesLibrary,
    definition: &NodeDefinitionId,
) -> Vec<&'a dyn InputPinView> {
    library
        .find(definition)
        .map(|node_def| node_def.input_pins())
        .unwrap_or_default()
}

/// The pin an image wire plugs into - dropped onto the node, or spliced with
/// it. The first image input rather than the first input at all: a
/// post-process's image is what a wire carries, and it is not always declared
/// first. `None` for a node that takes no image.
pub fn first_image_input(library: &NodesLibrary, definition: &NodeDefinitionId) -> Option<InputId> {
    input_pins_of(library, definition)
        .iter()
        .find(|pin| pin.data_type() == DataType::Image)
        .map(|pin| input_id(pin.name()))
}

/// The outputs to draw, by the same rule as [`input_pins_of`].
pub fn output_pin_specs_of(
    library: &NodesLibrary,
    definition: &NodeDefinitionId,
) -> Vec<OutputPinSpec> {
    library
        .find(definition)
        .map(|node_def| node_def.output_pin_specs())
        .unwrap_or_default()
}

/// The pin an image wire leaves from. `None` for a node producing no image -
/// and for a missing definition, which has no pins to answer with.
pub fn image_output_of(library: &NodesLibrary, definition: &NodeDefinitionId) -> Option<OutputId> {
    output_pin_specs_of(library, definition)
        .iter()
        .find(|spec| spec.data_type == DataType::Image)
        .map(|spec| output_id(&spec.name))
}

/// Distinguishes two instances of one definition, which would otherwise share
/// a variable-ID scope and fail to compile together. Node ids are never
/// recycled, so the label is stable for as long as the node exists - the
/// wider [[Node Identity]] question is what survives a save and a load.
pub fn instance_label(definition: &NodeDefinitionId, id: NodeId) -> String {
    format!("{} #{}", definition.name, id)
}

#[cfg(test)]
pub(crate) mod test_support {
    //! Shader fixtures and shortcuts shared by the document, node-graph and
    //! command tests.

    use super::*;
    use egui::Pos2;

    /// Declares an audio input *before* the image one, so a translation that
    /// used positions in `meta.INPUTS` would wire the image to the wrong pin:
    /// the compiler declares no pin for an audio input.
    pub const POST_PROCESS_WITH_AUDIO: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "sound", "TYPE": "audio" },
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

    /// Declares a float *before* its image input, so wiring a dropped image
    /// wire to the first pin would land on the float.
    pub const POST_PROCESS_WITH_FLOAT: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "amount", "TYPE": "float" },
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

    /// The same post-process after an edit: the image input moved first and a
    /// new input appeared - the positions of every pin changed.
    pub const POST_PROCESS_REORDERED: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "strength", "TYPE": "float" },
    { "NAME": "amount", "TYPE": "float" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

    pub const GENERATOR: &str = r#"/*
{
  "DESCRIPTION": "generator",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    pub fn def_id(name: &str) -> NodeDefinitionId {
        NodeDefinitionId {
            tab: "2D".into(),
            category: "Test".into(),
            name: name.into(),
        }
    }

    pub fn library() -> NodesLibrary {
        let mut library = NodesLibrary::new("nodes");
        library
            .add_or_replace_node(&def_id("generator.fs"), GENERATOR.into())
            .unwrap();
        library
            .add_or_replace_node(&def_id("post.fs"), POST_PROCESS_WITH_AUDIO.into())
            .unwrap();
        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_WITH_FLOAT.into(),
            )
            .unwrap();
        library
    }

    pub fn classical(name: &str) -> GraphNode {
        GraphNode::Classical(ClassicalNode {
            definition: def_id(name),
        })
    }

    /// Every fixture below is an ISF, and `DtnIsf` names its output "image".
    pub fn image_output(node: NodeId) -> egui_noodle::OutPin<NodeId> {
        egui_noodle::OutPin {
            node,
            output: output_id("image"),
        }
    }

    pub fn input(node: NodeId, name: &str) -> egui_noodle::InPin<NodeId> {
        egui_noodle::InPin {
            node,
            input: input_id(name),
        }
    }

    /// Adds a node the way a command would, through an edit.
    pub fn place(document: &mut Document, minter: &mut NodeIdMinter, name: &str) -> NodeId {
        let id = minter.mint();
        Edit::AddNode {
            id,
            payload: classical(name),
            pos: Pos2::ZERO,
        }
        .apply(document)
        .unwrap();
        id
    }

    pub fn wire(from: NodeId, to: NodeId, input_name: &str) -> Wire<NodeId> {
        Wire {
            from: image_output(from),
            to: input(to, input_name),
        }
    }

    pub fn add_wire(document: &mut Document, wire: Wire<NodeId>) {
        Edit::AddWire(wire).apply(document).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::node_graph::SwitcherCard;

    fn document() -> (Document, NodeIdMinter) {
        (Document::new(), NodeIdMinter::new().unwrap())
    }

    /// `post.fs` declares an audio input and an image one, and the compiler
    /// gives a pin to only the image - so the editor draws only the image.
    #[test]
    fn an_audio_input_declares_no_pin() {
        let library = library();
        let pins = input_pins_of(&library, &def_id("post.fs"));
        let names: Vec<&str> = pins.iter().map(|pin| pin.name()).collect();
        assert_eq!(names, vec!["inputImage"]);
    }

    #[test]
    fn a_wire_translates_to_the_input_it_was_drawn_against() {
        let library = library();
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        let ui_graph = document.to_ui_graph(&library, post).unwrap();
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
        document.prune_stale_wires(&library);

        let ui_graph = document.to_ui_graph(&library, post).unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
    }

    #[test]
    fn a_wire_into_an_input_the_shader_lost_is_removed_not_rewired() {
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
        document.prune_stale_wires(&library);

        assert!(document.graph().wires().is_empty());
        let ui_graph = document.to_ui_graph(&library, post).unwrap();
        assert!(ui_graph.connections.is_empty());
    }

    /// A shader that fails to parse mid-edit vanishes from the library for a
    /// moment; the user's wires must not vanish with it.
    #[test]
    fn wires_survive_a_definition_going_missing() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        document.prune_stale_wires(&NodesLibrary::new("nodes"));

        assert_eq!(document.graph().wires().len(), 1);
    }

    /// Two instances of one definition must not share a variable-ID scope.
    #[test]
    fn each_placed_node_gets_its_own_instance_label() {
        let library = library();
        let (mut document, mut minter) = document();
        place(&mut document, &mut minter, "generator.fs");
        let second = place(&mut document, &mut minter, "generator.fs");

        let ui_graph = document.to_ui_graph(&library, second).unwrap();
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
            payload: GraphNode::Switcher(switcher),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();

        let ui_graph = document.to_ui_graph(&library(), id).unwrap();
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
