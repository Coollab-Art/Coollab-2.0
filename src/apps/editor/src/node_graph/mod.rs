//! The node-graph canvas: the authored graph the user edits, and its
//! translation into the UI-agnostic `UiGraph` that `compiler-frontend`
//! compiles. `NodeGraphState` is the entry point - the app owns one, calls
//! `show` each frame and `to_ui_graph` when the graph is dirty.
//!
//! The graph itself is an `egui_noodle::Graph`; the canvas that draws it
//! reports what the user did as events, and this module is what decides what
//! they mean for Coollab. The drawing is split off: `style` builds the
//! `CanvasStyle`, `content` says how each node looks (pins, title, body), and
//! `switcher` holds the switcher node and its card-row body.
//!
//! Why the canvas is `egui-noodle` and not `egui-snarl`: `175-Node Graph Canvas.md`.

mod content;
mod style;
mod switcher;

pub use switcher::*;

use crate::theme::Palette;
use compiler::isf::{Metadata, VariableBlueprint};
use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary};
use compiler_frontend::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use content::{GraphContent, IMAGE_OUTPUT, input_id};
use egui::{Pos2, Ui};
use egui_noodle::{
    AnyPin, Canvas, CanvasEvent, CanvasStyle, ConnectionPolicy, Graph, InPin, InputId, NodeId,
    OutPin, Wire,
};
use style::v1_style;
use utils::{Error, Result};

pub struct NodeGraphState {
    pub graph: Graph<GraphNode>,
    pub canvas: Canvas,
    pub style: CanvasStyle,
    /// The node the preview renders. Follows the selection, and placing a node
    /// makes it the previewed one. Why the selection rather than the last node
    /// in topological order: `173-Editor Graph Preview.md`.
    pub preview_root: Option<NodeId>,
    /// Set whenever an edit invalidates the compiled graph.
    pub is_dirty: bool,
    /// The graph's topology revision when the compiled graph was last marked
    /// dirty. Moving a node does not bump it, so a drag does not recompile.
    last_topology_revision: u64,
}

impl NodeGraphState {
    /// Starts empty - right-clicking the canvas, or dropping a wire in empty
    /// space, is how nodes are added.
    pub fn new() -> Self {
        Self {
            graph: Graph::new(),
            canvas: Canvas::new(),
            style: v1_style(&Palette::dark()),
            preview_root: None,
            is_dirty: false,
            last_topology_revision: 0,
        }
    }

    /// Place a node, wiring it into whatever the nodes menu was opened for.
    pub fn insert_node(
        &mut self,
        request: &NodesMenuRequest,
        definition: NodeDefinitionId,
        library: &NodesLibrary,
    ) {
        let image_input = first_image_input(library, &definition);
        let position = match request {
            NodesMenuRequest::PlaceAt(position)
            | NodesMenuRequest::CompleteWire { position, .. } => *position,
            // Centred on the `+` that was clicked.
            NodesMenuRequest::InsertIntoWire { position, .. } => {
                *position - self.style.default_node_size / 2.0
            }
        };
        let node = self
            .graph
            .add_node(GraphNode::Classical(ClassicalNode { definition }), position);
        let image_output = OutPin {
            node,
            output: IMAGE_OUTPUT,
        };

        // Connecting fails only on a stale end, and there is nothing to plug
        // into then, so the results below are dropped. A node without an image
        // input cannot take an image wire; it is simply placed.
        let feeds_an_existing_node = match request {
            NodesMenuRequest::PlaceAt(_) => false,
            NodesMenuRequest::CompleteWire {
                dangling: DanglingWire::FromOutputs(outputs),
                ..
            } => {
                if let Some(input) = image_input {
                    for out_pin in outputs {
                        let _ = self.graph.connect(
                            *out_pin,
                            InPin { node, input },
                            ConnectionPolicy::Single,
                        );
                    }
                }
                false
            }
            NodesMenuRequest::CompleteWire {
                dangling: DanglingWire::ToInputs(inputs),
                ..
            } => {
                for in_pin in inputs {
                    let _ = self
                        .graph
                        .connect(image_output, *in_pin, ConnectionPolicy::Single);
                }
                true
            }
            NodesMenuRequest::InsertIntoWire { wire, .. } => {
                if let Some(input) = image_input {
                    let _ = self.graph.insert_into_wire(
                        *wire,
                        node,
                        input,
                        ConnectionPolicy::Single,
                        IMAGE_OUTPUT,
                    );
                    self.canvas.make_room(node, wire.to.node);
                }
                false
            }
        };

        // A node completing a wire into an existing node's input is upstream of
        // it, so the node being previewed should not change. Anything else - a
        // free node, one fed by a dropped output, one spliced into a wire - is
        // what the user just made and wants to see, so it is both previewed
        // and selected.
        if !feeds_an_existing_node {
            self.preview_root = Some(node);
            self.canvas.select_only(node);
        }
    }

    /// Call when the nodes library changed: wires into inputs a shader no
    /// longer declares are removed, and the graph is recompiled.
    pub fn library_changed(&mut self, library: &NodesLibrary) {
        self.prune_stale_wires(library);
        self.is_dirty = true;
    }

    /// Draws the canvas and applies what the user did to the graph. Returns
    /// what they asked the nodes menu for - the menu itself is drawn by the
    /// app, outside the dock, so it can be centred on screen.
    pub fn show(&mut self, ui: &mut Ui, library: &NodesLibrary) -> Option<NodesMenuRequest> {
        let response = self.canvas.show(
            ui,
            &mut self.graph,
            &mut GraphContent { library },
            &self.style,
        );

        let mut menu_request = None;
        for event in &response.events {
            match event {
                CanvasEvent::ContextMenuRequested { pos } => {
                    menu_request = Some(NodesMenuRequest::PlaceAt(*pos));
                }
                CanvasEvent::WireDropped { from, pos } => {
                    menu_request = Some(NodesMenuRequest::CompleteWire {
                        position: *pos,
                        dangling: match from {
                            AnyPin::Out(pin) => DanglingWire::FromOutputs(vec![*pin]),
                            AnyPin::In(pin) => DanglingWire::ToInputs(vec![*pin]),
                        },
                    });
                }
                CanvasEvent::WireInsertRequested { wire, pos } => {
                    menu_request = Some(NodesMenuRequest::InsertIntoWire {
                        wire: *wire,
                        position: *pos,
                    });
                }
                CanvasEvent::NodeDroppedOnWire { wire, node, .. } => {
                    self.graph.apply(event);
                    self.canvas.make_room(*node, wire.to.node);
                }
                // Moves, connections and deletions: what the canvas reports is
                // what we want, so the graph's plain response is right. Undo
                // will replace this with commands.
                other => self.graph.apply(other),
            }
        }

        // Following the selection is what makes clicking a node preview it. A
        // multi-selection names no single node to render, so it changes nothing.
        if let Some(&selected) = single(self.canvas.selection())
            && self.preview_root != Some(selected)
        {
            self.preview_root = Some(selected);
            self.is_dirty = true;
        }
        // A deleted node must not stay the preview root.
        if self
            .preview_root
            .is_some_and(|root| !self.graph.contains(root))
        {
            self.preview_root = None;
            self.is_dirty = true;
        }
        let revision = self.graph.topology_revision();
        if revision != self.last_topology_revision {
            self.last_topology_revision = revision;
            self.is_dirty = true;
        }

        menu_request
    }

    /// The authored graph in the UI-agnostic form `compiler-frontend` compiles.
    /// `None` when nothing is selected to preview.
    pub fn to_ui_graph(&self, library: &NodesLibrary) -> Result<Option<UiGraph>> {
        let Some(preview_root) = self.preview_root else {
            return Ok(None);
        };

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
                GraphNode::Classical(classical) => Ok(UiNode {
                    definition: classical.definition.clone(),
                    instance_label: instance_label(classical, id),
                }),
                GraphNode::Switcher(_) => Err(Error::from(
                    "the Switcher node cannot be compiled yet - its compiler is disabled pending the layer redesign. Remove it from the graph to preview.",
                )),
            })
            .collect::<Result<Vec<_>>>()?;

        let mut connections = Vec::new();
        for wire in self.graph.wires() {
            let Some(GraphNode::Classical(classical)) =
                self.graph.node(wire.to.node).map(|node| &node.payload)
            else {
                continue;
            };
            // A pin's id is the hash of its name, so the wire finds its input
            // whatever position the shader now declares it at.
            let inputs = connectable_inputs(library, &classical.definition);
            let Some(blueprint) = inputs
                .iter()
                .find(|blueprint| input_id(&blueprint.NAME) == wire.to.input)
            else {
                continue; // The input is gone; `prune_stale_wires` removes the wire.
            };
            connections.push(UiConnection {
                from: index_of(wire.from.node)?,
                to: index_of(wire.to.node)?,
                to_input: blueprint.NAME.clone(),
            });
        }

        Ok(Some(UiGraph {
            nodes: ui_nodes,
            connections,
            root: index_of(preview_root)?,
        }))
    }

    /// Removes wires into inputs their shader no longer declares - an input
    /// renamed or deleted while the graph was open. Left alone while a
    /// definition is *missing* altogether: that is a shader mid-reload or
    /// failing to parse, and the user's wires must survive it.
    fn prune_stale_wires(&mut self, library: &NodesLibrary) {
        let stale: Vec<Wire> = self
            .graph
            .wires()
            .iter()
            .copied()
            .filter(|wire| {
                let Some(GraphNode::Classical(classical)) =
                    self.graph.node(wire.to.node).map(|node| &node.payload)
                else {
                    return false;
                };
                if library.find(&classical.definition).is_none() {
                    return false;
                }
                !connectable_inputs(library, &classical.definition)
                    .iter()
                    .any(|blueprint| input_id(&blueprint.NAME) == wire.to.input)
            })
            .collect();
        for wire in stale {
            tracing::warn!(
                "removing a wire into an input that {:?} no longer declares",
                wire.to.node
            );
            self.graph.disconnect(wire);
        }
    }
}

/// The one element of a set, if it has exactly one.
fn single<T: Ord>(set: &std::collections::BTreeSet<T>) -> Option<&T> {
    if set.len() == 1 { set.first() } else { None }
}

/// What the user asked the nodes menu for. Positions are in graph space.
pub enum NodesMenuRequest {
    /// A right-click on empty canvas: the node they pick goes here.
    PlaceAt(Pos2),
    /// A wire dropped in empty space: the node they pick completes it, placed
    /// here.
    CompleteWire {
        position: Pos2,
        dangling: DanglingWire,
    },
    /// The `+` on a wire: the node they pick is spliced into it, centred here.
    InsertIntoWire { wire: Wire, position: Pos2 },
}

/// A wire dropped in empty space, waiting for a node to land on its loose end.
/// Several pins so a bundle of wires picked up together can be completed at once.
pub enum DanglingWire {
    /// Dragged from output pins: they feed the new node's image input.
    FromOutputs(Vec<OutPin>),
    /// Dragged from input pins: the new node's output feeds them.
    ToInputs(Vec<InPin>),
}

/// The pin an image wire plugs into - dropped onto the node, or spliced with
/// it. The first image input rather than the first input at all: a
/// post-process's image is what a wire carries, and it is not always declared
/// first. `None` for a node that takes no image.
pub(super) fn first_image_input(
    library: &NodesLibrary,
    definition: &NodeDefinitionId,
) -> Option<InputId> {
    connectable_inputs(library, definition)
        .iter()
        .find(|input| matches!(input.metadata, Metadata::Image {}))
        .map(|input| input_id(&input.NAME))
}

/// The inputs that become pins, which is **not** every ISF input: the compiler
/// declares no pin for an audio input (`input_pin_of_isf_input`), so drawing one
/// would offer a connection nothing downstream could make.
fn connectable_inputs<'a>(
    library: &'a NodesLibrary,
    definition: &NodeDefinitionId,
) -> Vec<&'a VariableBlueprint> {
    library
        .find(definition)
        .map(|node_def| {
            node_def
                .meta
                .INPUTS
                .iter()
                .filter(|input| {
                    !matches!(
                        input.metadata,
                        Metadata::Audio { .. } | Metadata::AudioFFT { .. }
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Distinguishes two instances of the same ISF, which would otherwise share a
/// variable-ID scope and fail to compile together. Node ids are never
/// recycled, so the label is stable for as long as the node exists - the
/// wider [[Node Identity]] question is what survives a save and a load.
fn instance_label(classical: &ClassicalNode, id: NodeId) -> String {
    format!("{} #{}", classical.definition.name, id.0)
}

pub enum GraphNode {
    /// An ISF node resolved by `NodeDefinitionId` against the `NodesLibrary`.
    Classical(ClassicalNode),
    /// A row of thumbnail cards. User clicks one to make it active.
    ///
    /// Nothing creates one today: the nodes menu cannot offer it while
    /// `compiler_frontend::compile_switcher` is disabled pending the layer
    /// redesign, and a graph holding one fails to compile. The UI is kept
    /// against that work - see [[Switcher]] and [[Layer]].
    #[allow(dead_code)]
    Switcher(SwitcherNode),
    // Future: Gradient, ImagePreview, ScriptBlock, ...
}

pub struct ClassicalNode {
    pub definition: NodeDefinitionId,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Declares an audio input *before* the image one, so a translation that
    /// used positions in `meta.INPUTS` would wire the image to the wrong pin:
    /// the compiler declares no pin for an audio input.
    const POST_PROCESS_WITH_AUDIO: &str = r#"/*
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
    const POST_PROCESS_WITH_FLOAT: &str = r#"/*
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
    const POST_PROCESS_REORDERED: &str = r#"/*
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

    const GENERATOR: &str = r#"/*
{
  "DESCRIPTION": "generator",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    fn def_id(name: &str) -> NodeDefinitionId {
        NodeDefinitionId {
            tab: "2D".into(),
            category: "Test".into(),
            name: name.into(),
        }
    }

    fn library() -> NodesLibrary {
        let mut library = NodesLibrary::default();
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

    /// Places a node the way the canvas menu does, with no wire to complete.
    fn place(state: &mut NodeGraphState, library: &NodesLibrary, name: &str) -> NodeId {
        state.insert_node(
            &NodesMenuRequest::PlaceAt(Pos2::ZERO),
            def_id(name),
            library,
        );
        state.preview_root.unwrap()
    }

    fn image_output(node: NodeId) -> OutPin {
        OutPin {
            node,
            output: IMAGE_OUTPUT,
        }
    }

    fn input(node: NodeId, name: &str) -> InPin {
        InPin {
            node,
            input: input_id(name),
        }
    }

    #[test]
    fn an_audio_input_declares_no_pin() {
        assert_eq!(connectable_inputs(&library(), &def_id("post.fs")).len(), 1);
    }

    #[test]
    fn a_wire_translates_to_the_input_it_was_drawn_against() {
        let library = library();
        let mut state = NodeGraphState::new();
        let generator = place(&mut state, &library, "generator.fs");
        let post = place(&mut state, &library, "post.fs");
        state
            .graph
            .connect(
                image_output(generator),
                input(post, "inputImage"),
                ConnectionPolicy::Single,
            )
            .unwrap();

        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
        // Placing a node makes it the preview root.
        assert_eq!(ui_graph.root, ui_graph.connections[0].to);
    }

    /// A wire dropped from an output carries an image, so it must find the
    /// node's image input rather than whatever input happens to come first.
    #[test]
    fn a_dropped_output_wire_lands_on_the_image_input() {
        let library = library();
        let mut state = NodeGraphState::new();
        let generator = place(&mut state, &library, "generator.fs");
        state.insert_node(
            &NodesMenuRequest::CompleteWire {
                position: Pos2::ZERO,
                dangling: DanglingWire::FromOutputs(vec![image_output(generator)]),
            },
            def_id("float_then_image.fs"),
            &library,
        );

        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
    }

    /// The `+` on a wire: the picked node ends up between the wire's two ends.
    #[test]
    fn a_node_picked_from_a_wires_plus_is_spliced_into_it() {
        let library = library();
        let mut state = NodeGraphState::new();
        let generator = place(&mut state, &library, "generator.fs");
        let post = place(&mut state, &library, "post.fs");
        let wire = Wire {
            from: image_output(generator),
            to: input(post, "inputImage"),
        };
        state
            .graph
            .connect(wire.from, wire.to, ConnectionPolicy::Single)
            .unwrap();

        state.insert_node(
            &NodesMenuRequest::InsertIntoWire {
                wire,
                position: Pos2::ZERO,
            },
            def_id("float_then_image.fs"),
            &library,
        );

        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_eq!(ui_graph.connections.len(), 2);
        assert!(
            !state.graph.wires().contains(&wire),
            "the original wire is replaced by the two through the new node"
        );
        assert!(
            ui_graph
                .connections
                .iter()
                .all(|connection| connection.to_input == "inputImage")
        );
    }

    /// The node completing the wire is upstream of the one being previewed, so
    /// it must not steal the preview.
    #[test]
    fn a_dropped_input_wire_leaves_the_preview_root_alone() {
        let library = library();
        let mut state = NodeGraphState::new();
        let post = place(&mut state, &library, "float_then_image.fs");
        state.insert_node(
            &NodesMenuRequest::CompleteWire {
                position: Pos2::ZERO,
                dangling: DanglingWire::ToInputs(vec![input(post, "inputImage")]),
            },
            def_id("generator.fs"),
            &library,
        );

        assert_eq!(state.preview_root, Some(post));
        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
    }

    /// The bug the positional translation had: editing a shader so its inputs
    /// change position must leave every wire on the input it was drawn against.
    #[test]
    fn reordering_a_shaders_inputs_leaves_wires_on_their_input() {
        let mut library = library();
        let mut state = NodeGraphState::new();
        let generator = place(&mut state, &library, "generator.fs");
        let post = place(&mut state, &library, "float_then_image.fs");
        state
            .graph
            .connect(
                image_output(generator),
                input(post, "inputImage"),
                ConnectionPolicy::Single,
            )
            .unwrap();

        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_REORDERED.into(),
            )
            .unwrap();
        state.library_changed(&library);

        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
    }

    #[test]
    fn a_wire_into_an_input_the_shader_lost_is_removed_not_rewired() {
        let mut library = library();
        let mut state = NodeGraphState::new();
        let generator = place(&mut state, &library, "generator.fs");
        let post = place(&mut state, &library, "float_then_image.fs");
        state
            .graph
            .connect(
                image_output(generator),
                input(post, "amount"),
                ConnectionPolicy::Single,
            )
            .unwrap();

        // `amount` is gone, `inputImage` sits where it used to be.
        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_WITH_AUDIO.into(),
            )
            .unwrap();
        state.library_changed(&library);

        assert!(state.graph.wires().is_empty());
        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert!(ui_graph.connections.is_empty());
    }

    /// A shader that fails to parse mid-edit vanishes from the library for a
    /// moment; the user's wires must not vanish with it.
    #[test]
    fn wires_survive_a_definition_going_missing() {
        let library = library();
        let mut state = NodeGraphState::new();
        let generator = place(&mut state, &library, "generator.fs");
        let post = place(&mut state, &library, "float_then_image.fs");
        state
            .graph
            .connect(
                image_output(generator),
                input(post, "inputImage"),
                ConnectionPolicy::Single,
            )
            .unwrap();

        state.library_changed(&NodesLibrary::default());

        assert_eq!(state.graph.wires().len(), 1);
    }

    /// Two instances of one definition must not share a variable-ID scope.
    #[test]
    fn each_placed_node_gets_its_own_instance_label() {
        let library = library();
        let mut state = NodeGraphState::new();
        place(&mut state, &library, "generator.fs");
        place(&mut state, &library, "generator.fs");

        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_ne!(
            ui_graph.nodes[0].instance_label,
            ui_graph.nodes[1].instance_label
        );
    }

    #[test]
    fn nothing_selected_yields_no_graph() {
        let state = NodeGraphState::new();
        assert!(state.to_ui_graph(&library()).unwrap().is_none());
    }

    #[test]
    fn a_switcher_in_the_graph_is_rejected() {
        let mut state = NodeGraphState::new();
        place(&mut state, &library(), "generator.fs");
        state.graph.add_node(
            GraphNode::Switcher(SwitcherNode::with_placeholder_cards(1)),
            Pos2::ZERO,
        );
        assert!(state.to_ui_graph(&library()).is_err());
    }
}
