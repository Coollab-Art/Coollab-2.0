//! The node-graph canvas: the authored graph the user edits, and its
//! translation into the UI-agnostic `UiGraph` that `compiler-frontend`
//! compiles. `NodeGraphState` is the entry point - the app owns one, calls
//! `show` each frame and `to_ui_graph` when the graph is dirty.
//!
//! The drawing is split off: `style` builds the `SnarlStyle`, `viewer`
//! implements snarl's `SnarlViewer` (pins, headers, menus), and `switcher`
//! holds the switcher node and its card-row body.

mod style;
mod switcher;
mod viewer;

pub use switcher::*;

use crate::theme::Palette;
use compiler::isf::{Metadata, VariableBlueprint};
use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary};
use compiler_frontend::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use egui::{Pos2, Ui, Vec2};
use egui_snarl::{InPinId, NodeId, OutPinId, Snarl, ui::SnarlStyle, ui::SnarlWidget};
use style::v1_style;
use utils::{Error, Result};
use viewer::GraphViewer;

pub struct NodeGraphState {
    pub snarl: Snarl<GraphNode>,
    pub style: SnarlStyle,
    /// Centre of the area snarl drew into last frame, in screen space.
    /// See `viewport_shift` for why we track it.
    last_viewport_center: Option<Pos2>,
    /// The node the preview renders. Ours rather than a read of snarl's
    /// selection, because snarl exposes reading the selection but not setting
    /// it, and placing a node has to make it the previewed one.
    /// Why the selection rather than the last node in topological order:
    /// `173-Editor Graph Preview.md`.
    pub preview_root: Option<NodeId>,
    /// Set whenever an edit invalidates the compiled graph.
    pub is_dirty: bool,
    /// How many nodes there were last frame, to notice a deletion.
    last_node_count: Option<usize>,
}

impl NodeGraphState {
    /// Starts empty - right-clicking the canvas, or dropping a wire in empty
    /// space, is how nodes are added.
    pub fn new() -> Self {
        Self {
            snarl: Snarl::new(),
            style: v1_style(&Palette::dark()),
            last_viewport_center: None,
            preview_root: None,
            is_dirty: false,
            last_node_count: None,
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
        let node = self.snarl.insert_node(
            request.position,
            GraphNode::Classical(ClassicalNode { definition }),
        );
        self.is_dirty = true;

        // A node completing a wire into an existing node's input is upstream of
        // it, so the node being previewed should not change. Anything else - a
        // free node, or one fed by a dropped output - is what the user just made
        // and wants to see.
        if !matches!(request.dangling_wire, Some(DanglingWire::ToInputs(_))) {
            self.preview_root = Some(node);
        }

        match &request.dangling_wire {
            None => {}
            Some(DanglingWire::FromOutputs(outputs)) => {
                // Nothing to plug the wire into if the node takes no image.
                if let Some(input) = image_input {
                    for out_pin in outputs {
                        self.snarl.connect(*out_pin, InPinId { node, input });
                    }
                }
            }
            Some(DanglingWire::ToInputs(inputs)) => {
                for in_pin in inputs {
                    self.snarl.connect(OutPinId { node, output: 0 }, *in_pin);
                }
            }
        }
    }

    /// Draws the canvas. Returns what the user asked the nodes menu for - the
    /// menu itself is drawn by the app, outside the dock, so it can be centred
    /// on screen rather than living in snarl's transformed sublayer.
    pub fn show(&mut self, ui: &mut Ui, library: &NodesLibrary) -> Option<NodesMenuRequest> {
        let viewport_shift = self.viewport_shift(ui);
        let mut menu_request = None;
        let mut edited = false;
        let widget = SnarlWidget::new()
            .id(egui::Id::new("coollab_node_graph"))
            .style(self.style);
        widget.show(
            &mut self.snarl,
            &mut GraphViewer {
                library,
                viewport_shift,
                menu_request: &mut menu_request,
                edited: &mut edited,
            },
            ui,
        );
        self.is_dirty |= edited;

        // Following the selection is what makes clicking a node preview it. A
        // multi-selection names no single node to render, so it changes nothing.
        if let [selected] = widget.get_selected_nodes(ui)[..]
            && self.preview_root != Some(selected)
        {
            self.preview_root = Some(selected);
            self.is_dirty = true;
        }
        // Snarl deletes nodes itself, with no viewer hook to observe it, so the
        // count is what tells us. A deleted node must not stay the preview root.
        let node_count = self.snarl.node_ids().count();
        if self.last_node_count.replace(node_count) != Some(node_count) {
            self.is_dirty = true;
        }
        if self
            .preview_root
            .is_some_and(|root| self.snarl.get_node(root).is_none())
        {
            self.preview_root = None;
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

        // Snarl's NodeIds are sparse, so index by position in this list.
        let ids: Vec<NodeId> = self.snarl.node_ids().map(|(id, _)| id).collect();
        let index_of = |id: NodeId| {
            ids.iter()
                .position(|candidate| *candidate == id)
                .map(UiNodeIndex)
                .ok_or_else(|| Error::from("a wire refers to a node that is not in the graph"))
        };

        let nodes = ids
            .iter()
            .map(|id| match &self.snarl[*id] {
                GraphNode::Classical(classical) => Ok(UiNode {
                    definition: classical.definition.clone(),
                    instance_label: instance_label(classical, *id),
                }),
                GraphNode::Switcher(_) => Err(Error::from(
                    "the Switcher node cannot be compiled yet - its compiler is disabled pending the layer redesign. Remove it from the graph to preview.",
                )),
            })
            .collect::<Result<Vec<_>>>()?;

        let mut connections = Vec::new();
        for (out_pin, in_pin) in self.snarl.wires() {
            let GraphNode::Classical(classical) = &self.snarl[in_pin.node] else {
                continue;
            };
            // The same list the pins were drawn from, so a wire's position maps
            // back to the input it was drawn against.
            let inputs = connectable_inputs(library, &classical.definition);
            let Some(blueprint) = inputs.get(in_pin.input) else {
                continue; // The definition lost this input since the wire was drawn.
            };
            connections.push(UiConnection {
                from: index_of(out_pin.node)?,
                to: index_of(in_pin.node)?,
                to_input: blueprint.NAME.clone(),
            });
        }

        Ok(Some(UiGraph {
            nodes,
            connections,
            root: index_of(preview_root)?,
        }))
    }

    /// How far the panel hosting the graph moved since the last frame.
    ///
    /// Snarl persists its pan/zoom as a graph-space -> *screen*-space transform,
    /// so it is anchored to absolute screen coordinates rather than to the panel
    /// it lives in: move or resize the dock tab and the graph slides out from
    /// under the cursor. Feeding this delta through `current_transform` keeps the
    /// content still. See `172-Editor UI Libraries.md`.
    ///
    /// The tracked point is the panel's *centre*, not a corner: the two are
    /// equivalent when the panel merely moves, but on a resize a corner glues the
    /// graph to that corner and drags whatever you were looking at off toward the
    /// opposite one, whereas the centre stays where it is.
    fn viewport_shift(&mut self, ui: &Ui) -> Vec2 {
        let center = ui.max_rect().center();
        let shift = match self.last_viewport_center {
            Some(previous) => center - previous,
            None => Vec2::ZERO,
        };
        self.last_viewport_center = Some(center);
        shift
    }
}

/// What the user asked the nodes menu for.
pub struct NodesMenuRequest {
    /// Where the node they pick goes, in graph space.
    pub position: Pos2,
    /// The wire they dropped in empty space, for the node to complete.
    pub dangling_wire: Option<DanglingWire>,
}

/// A wire dropped in empty space, waiting for a node to land on its loose end.
/// Several pins because snarl supports dragging a bundle of wires at once.
pub enum DanglingWire {
    /// Dragged from output pins: they feed the new node's image input.
    FromOutputs(Vec<OutPinId>),
    /// Dragged from input pins: the new node's output feeds them.
    ToInputs(Vec<InPinId>),
}

/// The pin a dropped image wire plugs into. The first image input rather than
/// the first input at all: a post-process's image is what a wire carries, and it
/// is not always declared first.
fn first_image_input(library: &NodesLibrary, definition: &NodeDefinitionId) -> Option<usize> {
    connectable_inputs(library, definition)
        .iter()
        .position(|input| matches!(input.metadata, Metadata::Image {}))
}

/// The inputs that become pins, which is **not** every ISF input: the compiler
/// declares no pin for an audio input (`input_pin_of_isf_input`), so drawing one
/// would offer a connection nothing downstream could make. One list feeds both
/// the pins we draw and the wires we translate, so the two cannot disagree.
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
/// variable-ID scope and fail to compile together. The node id makes it unique
/// within a session; it is *not* stable across a save/load, which is the wider
/// [[Node Identity]] question this only sidesteps.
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
    use egui_snarl::{InPinId, OutPinId};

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
    /// wire to pin 0 would land on the float.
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
            &NodesMenuRequest {
                position: Pos2::ZERO,
                dangling_wire: None,
            },
            def_id(name),
            library,
        );
        state.preview_root.unwrap()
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
        state.snarl.connect(
            OutPinId {
                node: generator,
                output: 0,
            },
            InPinId {
                node: post,
                input: 0,
            },
        );

        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        // Not "sound", which is what pin index 0 of `meta.INPUTS` would give.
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
            &NodesMenuRequest {
                position: Pos2::ZERO,
                dangling_wire: Some(DanglingWire::FromOutputs(vec![OutPinId {
                    node: generator,
                    output: 0,
                }])),
            },
            def_id("float_then_image.fs"),
            &library,
        );

        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
    }

    /// The node completing the wire is upstream of the one being previewed, so
    /// it must not steal the preview.
    #[test]
    fn a_dropped_input_wire_leaves_the_preview_root_alone() {
        let library = library();
        let mut state = NodeGraphState::new();
        let post = place(&mut state, &library, "float_then_image.fs");
        state.insert_node(
            &NodesMenuRequest {
                position: Pos2::ZERO,
                dangling_wire: Some(DanglingWire::ToInputs(vec![InPinId {
                    node: post,
                    input: 1,
                }])),
            },
            def_id("generator.fs"),
            &library,
        );

        assert_eq!(state.preview_root, Some(post));
        let ui_graph = state.to_ui_graph(&library).unwrap().unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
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
        state.snarl.insert_node(
            Pos2::ZERO,
            GraphNode::Switcher(SwitcherNode::with_placeholder_cards(1)),
        );
        assert!(state.to_ui_graph(&library()).is_err());
    }
}
