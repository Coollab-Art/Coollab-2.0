//! The node-graph canvas: the view over the `Document` the user edits. The app
//! owns one `NodeGraphState`, calls `show` each frame, and reads
//! `preview_root` to know what to render.
//!
//! The canvas is an `egui_noodle::Canvas`; it reports what the user did as
//! events, and this module turns each into a command - it never touches the
//! document itself. The drawing is split off: `style` builds the
//! `CanvasStyle`, `content` says how each node looks (pins, title, body), and
//! `switcher` holds the switcher node and its card-row body.
//!
//! Why the canvas is `egui-noodle` and not `egui-snarl`: `175-Node Graph Canvas.md`.

mod content;
mod scene_bar;
mod style;
mod switcher;

pub use content::GraphContent;
pub use switcher::*;

use crate::command::commands::Placing;
use crate::command::keymap::{Chord, keyboard_is_free};
use crate::command::{CoalesceKey, CommandQueue, commands};
use crate::document::{Document, GraphNode, NodeId, Scene, SceneId};
use crate::errors::{Errors, take_highlighted_node};
use crate::project::{Origins, PlaceAt};
use crate::theme::Palette;
use compiler_frontend::scene_library::SceneLibrary;
use egui::{Key, Modifiers, Pos2, Ui, Vec2};
use egui_noodle::{
    AnyPin, Canvas, CanvasEvent, CanvasStyle, Graph, InPin, MovePhase, OutPin, Wire,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use style::v1_style;

pub struct NodeGraphState {
    /// The shown scene's: its pan, zoom and selection.
    pub canvas: Canvas<NodeId>,
    pub style: CanvasStyle,
    /// The last node that was selected on its own. The preview follows it,
    /// and placing a node selects it, so the preview follows that too. A
    /// multi-selection names no single node to render, so it changes nothing.
    /// Why the selection rather than the last node in topological order:
    /// `173-Editor Graph Preview.md`. A placeholder until the graph has a real
    /// output.
    last_single_selection: Option<NodeId>,
    /// The scene the canvas shows. `None` until the first frame shows one.
    shown: Option<SceneId>,
    /// The other scenes' canvases and last single selections, as they were
    /// left: switching back finds the view where it was.
    stashed: BTreeMap<SceneId, (Canvas<NodeId>, Option<NodeId>)>,
    /// The scene whose name is being typed in the scene bar, and the name so
    /// far.
    renaming: Option<(SceneId, String)>,
}

impl NodeGraphState {
    /// Starts empty - right-clicking the canvas, or dropping a wire in empty
    /// space, is how nodes are added.
    pub fn new() -> Self {
        Self {
            canvas: Canvas::new(),
            style: v1_style(&Palette::dark()),
            last_single_selection: None,
            shown: None,
            stashed: BTreeMap::new(),
            renaming: None,
        }
    }

    /// The scene the canvas shows: the one last shown while it exists, the
    /// first one otherwise. `None` only while the project has no scene.
    pub fn shown_scene(&self, document: &Document) -> Option<SceneId> {
        self.shown
            .filter(|shown| document.scene(*shown).is_some())
            .or_else(|| document.scenes().next().map(|(id, _)| id))
    }

    /// The graph of the scene the canvas shows.
    pub fn shown_graph<'a>(&self, document: &'a Document) -> Option<&'a Graph<GraphNode, NodeId>> {
        Some(document.scene(self.shown_scene(document)?)?.graph())
    }

    /// Shows `scene`, keeping the view of the one shown until now.
    pub fn show_scene(&mut self, scene: SceneId) {
        if self.shown == Some(scene) {
            return;
        }
        let (canvas, last_single_selection) = self
            .stashed
            .remove(&scene)
            .unwrap_or_else(|| (Canvas::new(), None));
        let previous = (
            std::mem::replace(&mut self.canvas, canvas),
            std::mem::replace(&mut self.last_single_selection, last_single_selection),
        );
        if let Some(shown) = self.shown.replace(scene) {
            self.stashed.insert(shown, previous);
        }
    }

    /// The node the preview renders. Derived, so it cannot dangle: a deleted
    /// node simply stops being it.
    pub fn preview_root(&self, document: &Document) -> Option<NodeId> {
        self.last_single_selection
            .filter(|root| document.contains(*root))
    }

    pub fn select_only(&mut self, id: NodeId) {
        self.canvas.select_only(id);
        self.last_single_selection = Some(id);
    }

    pub fn set_selection(&mut self, nodes: BTreeSet<NodeId>) {
        if let Some(&only) = single(&nodes) {
            self.last_single_selection = Some(only);
        }
        self.canvas.set_selection(nodes);
    }

    /// Draws the canvas and turns what the user did into commands. The menu
    /// the commands may open is drawn by the app, outside the dock, so it can
    /// be centred on screen.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        document: &Document,
        library: &SceneLibrary,
        origins: &Origins,
        commands: &mut CommandQueue,
        errors: &Errors,
    ) {
        let Some(scene) = self.shown_scene(document) else {
            return;
        };
        self.show_scene(scene);
        scene_bar::show(ui, document, scene, &mut self.renaming, commands);
        let Some(graph) = document.scene(scene).map(Scene::graph) else {
            return;
        };
        let response = self.canvas.show(
            ui,
            graph,
            &mut GraphContent::new(
                library,
                document,
                document
                    .outdated_copies(library)
                    .into_iter()
                    .chain(origins.updates.keys().copied())
                    .collect(),
                commands,
                errors.node_errors(),
                take_highlighted_node(ui.ctx()),
            ),
            &self.style,
        );

        for event in response.events {
            match event {
                CanvasEvent::ContextMenuRequested { pos } => {
                    commands.push(commands::nodes_menu::Open {
                        context: NodesMenuContext::Place,
                        at: Some(pos),
                    });
                }
                CanvasEvent::WireDropped { from, pos } => {
                    commands.push(commands::nodes_menu::Open {
                        context: NodesMenuContext::CompleteWire(match from {
                            AnyPin::Out(pin) => DanglingWire::FromOutputs(vec![pin]),
                            AnyPin::In(pin) => DanglingWire::ToInputs(vec![pin]),
                        }),
                        at: Some(pos),
                    });
                }
                CanvasEvent::WireInsertRequested { wire, pos } => {
                    commands.push(commands::nodes_menu::Open {
                        context: NodesMenuContext::InsertIntoWire(wire),
                        at: Some(pos),
                    });
                }
                CanvasEvent::NodeDroppedOnWire {
                    wire,
                    node,
                    input,
                    output,
                    ..
                } => {
                    commands.push(commands::graph::SpliceNodeIntoWire {
                        node,
                        wire,
                        input,
                        output,
                    });
                }
                // The drag is written once, where it was dropped: every frame
                // written would stay in the document's history for good, and
                // the canvas draws the nodes where they are dragged anyway
                // (`209-Undo Scope and Drag Preview.md`). The entry is closed
                // so the next drag of the same nodes is an undo step of its own.
                // TODO(Multi-User) send the `Ongoing` moves on the live channel,
                // so peers see the drag.
                CanvasEvent::NodesMoved {
                    moves,
                    phase: MovePhase::Finished,
                } => {
                    let key = CoalesceKey::NodePositions(
                        moves.iter().map(|node_move| node_move.id).collect(),
                    );
                    commands.push(commands::graph::MoveNodes { moves });
                    commands.push(commands::history::EndEntry { key });
                }
                CanvasEvent::NodesMoved {
                    phase: MovePhase::Ongoing,
                    ..
                } => {}
                CanvasEvent::DeleteRequested {
                    nodes,
                    wires,
                    bridges,
                } => {
                    commands.push(commands::graph::Delete {
                        nodes,
                        wires,
                        bridges,
                    });
                }
                // The policy the canvas reports is the one `content` declared,
                // which is `Single` for every input: the command knows.
                CanvasEvent::ConnectRequested { from, to, .. } => {
                    commands.push(commands::graph::Connect { from, to });
                }
                // Selection is view state, read below.
                CanvasEvent::SelectionChanged { .. } => {}
            }
        }

        if let Some(&selected) = single(&self.canvas.selection().nodes) {
            self.last_single_selection = Some(selected);
        }
    }

    /// Arrow keys nudge the selection. Every repeat is a command; they
    /// coalesce into one undo entry, which the key's release closes. Nothing
    /// happens unless the keyboard is free.
    pub fn issue_nudge_commands(&self, ui: &Ui, commands: &mut CommandQueue) {
        /// How far one arrow-key press nudges the selected nodes, in graph units.
        const NUDGE: f32 = 10.0;

        if !keyboard_is_free(ui.ctx()) {
            return;
        }
        let selection = &self.canvas.selection().nodes;
        let arrows = [
            (Key::ArrowLeft, Vec2::new(-NUDGE, 0.0)),
            (Key::ArrowRight, Vec2::new(NUDGE, 0.0)),
            (Key::ArrowUp, Vec2::new(0.0, -NUDGE)),
            (Key::ArrowDown, Vec2::new(0.0, NUDGE)),
        ];
        for (key, delta) in arrows {
            let chord = Chord::logical(Modifiers::NONE, key);
            if !selection.is_empty() && chord.consume(ui) {
                commands.push(commands::graph::MoveNodesBy {
                    nodes: selection.clone(),
                    delta,
                });
            }
            if chord.released(ui) {
                commands.push(commands::history::EndEntry {
                    key: CoalesceKey::NodePositions(selection.clone()),
                });
            }
        }
    }

    /// F focuses the selection, or the whole graph when nothing is
    /// selected; Home always the whole graph, as in Blender, so it is shown
    /// whole without losing the selection. Only while the keyboard is free.
    pub fn issue_view_commands(&self, ui: &Ui, commands: &mut CommandQueue) {
        if !keyboard_is_free(ui.ctx()) {
            return;
        }
        let target = if Chord::logical(Modifiers::NONE, Key::Home).consume(ui) {
            Some(commands::canvas::FocusTarget::All)
        } else if Chord::logical(Modifiers::NONE, Key::F).consume(ui) {
            Some(if self.canvas.selection().nodes.is_empty() {
                commands::canvas::FocusTarget::All
            } else {
                commands::canvas::FocusTarget::Selection
            })
        } else {
            None
        };
        if let Some(target) = target {
            commands.push(commands::canvas::Focus { target });
        }
    }
}

impl NodeGraphState {
    /// Ctrl+C/X/V - which egui hands over as events, the pasted text with
    /// them - copy, cut and paste. On the selection of the
    /// shown scene, and only while the keyboard is free. A paste lands under
    /// the pointer when it is over the canvas, at the centre of the view
    /// otherwise.
    pub fn issue_clipboard_commands(
        &self,
        ui: &Ui,
        document: &Document,
        commands: &mut CommandQueue,
    ) {
        if !keyboard_is_free(ui.ctx()) {
            return;
        }
        let selection = &self.canvas.selection().nodes;
        ui.input(|input| {
            for event in &input.events {
                match event {
                    egui::Event::Copy if !selection.is_empty() => {
                        commands.push(commands::graph::Copy {
                            nodes: selection.clone(),
                        });
                    }
                    egui::Event::Cut if !selection.is_empty() => {
                        commands.push(commands::graph::Cut {
                            nodes: selection.clone(),
                        });
                    }
                    egui::Event::Paste(text) => {
                        if let Some(scene) = self.shown_scene(document) {
                            let at = self
                                .canvas
                                .hovered()
                                .pos
                                .unwrap_or_else(|| self.canvas.layout().viewport.center());
                            commands.push(commands::graph::Paste {
                                scene,
                                at,
                                text: text.clone(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        });
    }
}

impl NodeGraphState {
    /// What is dropped on the editor: a scene dragged from the Project tab
    /// is placed where it lands on the canvas, and files from the operating
    /// system are imported - placed where they land when that is the canvas.
    pub fn issue_drop_commands(&self, ui: &Ui, document: &Document, commands: &mut CommandQueue) {
        let Some(scene) = self.shown_scene(document) else {
            return;
        };
        let at = self.canvas.hovered().pos;
        if let Some(at) = at
            && ui.input(|input| input.pointer.any_released())
            && let Some(placing) = egui::DragAndDrop::take_payload::<Placing>(ui.ctx())
        {
            commands.push(commands::graph::AddNode {
                definition: (*placing).clone(),
                scene,
                pos: at,
            });
        }
        let files: Vec<PathBuf> = ui.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_owned())
                // A browser's file has no path.
                .filter(|path| !path.as_os_str().is_empty())
                .collect()
        });
        if !files.is_empty() {
            commands.push(commands::project::Import {
                paths: files,
                large_files: None,
                place_at: at.map(|at| PlaceAt { scene, at }),
            });
        }
    }
}

/// The one element of a set, if it has exactly one.
fn single<T: Ord>(set: &BTreeSet<T>) -> Option<&T> {
    if set.len() == 1 { set.first() } else { None }
}

/// The nodes menu is open, and this is what the node the user picks will do.
pub struct NodesMenuRequest {
    pub context: NodesMenuContext,
    /// Where a placed node goes.
    pub scene: SceneId,
    /// Graph space: where the picked node goes.
    pub at: Pos2,
}

/// What a node picked from the menu does once placed.
#[derive(serde::Deserialize, schemars::JsonSchema)]
pub enum NodesMenuContext {
    /// Just placed - a right-click on empty canvas, or the palette.
    Place,
    /// Completes a wire dropped in empty space.
    CompleteWire(DanglingWire),
    /// Spliced into this wire, centred on the `+` that was clicked.
    InsertIntoWire(#[schemars(with = "crate::command::schema::Wire")] Wire<NodeId>),
}

/// A wire dropped in empty space, waiting for a node to land on its loose end.
/// Several pins so a bundle of wires picked up together can be completed at once.
#[derive(serde::Deserialize, schemars::JsonSchema)]
pub enum DanglingWire {
    /// Dragged from output pins: they feed the new node's image input.
    FromOutputs(#[schemars(with = "Vec<crate::command::schema::OutPin>")] Vec<OutPin<NodeId>>),
    /// Dragged from input pins: the new node's output feeds them.
    ToInputs(#[schemars(with = "Vec<crate::command::schema::InPin>")] Vec<InPin<NodeId>>),
}
