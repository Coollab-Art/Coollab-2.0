//! The node-graph canvas: the view over the `Document` the user edits. The app
//! owns one `NodeGraphState`, calls `show` each frame, and reads
//! `rendered_ui_node` to know what to render: an Output UiNode of the shown
//! scene.
//!
//! The canvas is an `egui_noodle::Canvas`; it reports what the user did as
//! events, and this module turns each into a command - it never touches the
//! document itself.
//!
//! Why the canvas is `egui-noodle` and not `egui-snarl`: `175-Node Graph Canvas.md`.

mod content;
mod scene_bar;
mod style;
mod switcher_grid;

pub use content::{GraphContent, PerformanceBadges, node_toggles};
#[cfg(test)]
pub(crate) use switcher_grid::cell_label;

use crate::command::commands::Placing;
use crate::command::commands::switcher::{RemoveClip, RemoveLayer};
use crate::command::keymap::Chord;
use crate::command::{CoalesceKey, CommandQueue, commands};
use crate::document::{
    Document, GridCell, HolderId, NodeId, OutputUiNode, Pin, PinKind, ProjectedNode, SceneId,
    UiNodeKind, WirePlug, output_ui_nodes,
};
use crate::editor_state::Thumbnails;
use crate::errors::{Errors, take_highlighted_nodes};
use crate::placeable::PlaceAt;
use crate::placeable::{DanglingWire, WireToFit};
use crate::project::Origins;
use crate::switchers_shown::SwitchersShown;
use crate::theme::Theme;
use crate::widgets::{self, Enabled};
use coollab_formats::LayerId;
use egui::{Key, Modifiers, Stroke, Ui, Vec2};
use egui_noodle::{
    AnyPin, Canvas, CanvasEvent, CanvasStyle, Graph, InPin, MovePhase, OutPin, Selection,
    keyboard_is_free,
};
use serde::Serialize;
use slots::{QuickFix, Side, SlotId, SlotPath, SlotType};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use style::v1_style;
use switcher_grid::{GridContext, GridView};

pub struct NodeGraphState {
    /// The shown scene's: its pan, zoom and selection, while it is a graph.
    pub canvas: Canvas<NodeId>,
    /// What the grid selects, while the shown scene is a Switcher.
    grid_selection: Option<GridSelection>,
    pub style: CanvasStyle,
    /// What `style` and the type colours are for.
    pub theme: Theme,
    /// The last UiNode selected on its own. A multi-selection names no
    /// single UiNode, so it changes nothing.
    last_single_selection: Option<NodeId>,
    /// The output of the shown scene picked in the Preview tab, of a scene
    /// of several; `None` for its first.
    picked_output: Option<SlotId>,
    /// The UiNode a test renders in place of the scene's output, whatever it
    /// gives: a Table included, which no Output UiNode holds yet
    /// (`349-Preview This Node Removed.md`). A particle scene is rendered
    /// whole regardless.
    // TODO(Editor) drop it once an Output UiNode can hold a Table, the tests
    // wiring what they read into an Output as the user does.
    #[cfg(test)]
    rendered_in_tests: Option<NodeId>,
    /// The scene the canvas shows. `None` until the first frame shows one.
    shown: Option<SceneId>,
    /// The other scenes' views, as they were left: switching back finds
    /// each where it was.
    stashed: BTreeMap<SceneId, SceneView>,
    /// The scene whose name is being typed in the scene bar, and the name so
    /// far.
    renaming: Option<(SceneId, String)>,
    /// The pin a right-click opened a menu for, while it is open.
    pin_menu: Option<PinMenu>,
    /// The UiNode a right-click opened a menu for, while it is open.
    node_menu: Option<NodeMenu>,
    /// The UiNode whose Update button opened its menu of updates, while it is open.
    update_menu: Option<NodeMenu>,
    /// The UiNodes offered to insert on a wire dropped on an input it does not
    /// plug into, while the menu is open.
    quick_fix_menu: Option<QuickFixMenu>,
    /// The grid of a Switcher scene shown, in place of the canvas.
    grid: GridView,
}

/// A scene's view, kept while another scene is shown.
#[derive(Default)]
struct SceneView {
    canvas: Canvas<NodeId>,
    grid_selection: Option<GridSelection>,
    last_single_selection: Option<NodeId>,
    picked_output: Option<SlotId>,
}

/// What the view of the shown scene selects.
#[derive(Clone, Copy, Debug)]
pub enum ViewSelection<'a> {
    /// A graph's canvas: UiNodes and wires.
    Canvas(&'a Selection<NodeId>),
    /// A Switcher's grid: a clip, a layer, or nothing.
    Grid(Option<GridSelection>),
}

/// What a Switcher's grid selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GridSelection {
    Clip(NodeId),
    Layer(LayerId),
}

impl GridSelection {
    /// What the grid selects to show `holder`: the clip or the layer it is, or holding it, for a
    /// placement nested in one. `None` for a holder of no Switcher.
    pub fn showing(document: &Document, holder: HolderId) -> Option<Self> {
        let switcher = document.switcher(document.scene_of(holder)?)?;
        Some(match switcher.root_of(holder) {
            HolderId::Node(clip) => GridSelection::Clip(clip),
            HolderId::Layer(layer) => GridSelection::Layer(layer),
        })
    }

    pub fn holder(self) -> HolderId {
        match self {
            GridSelection::Clip(clip) => clip.into(),
            GridSelection::Layer(layer) => layer.into(),
        }
    }
}

/// The menu of what could make a refused wire plug: the UiNodes that could
/// fix its types, or the input of its source to unplug.
struct QuickFixMenu {
    from: OutPin<NodeId>,
    to: InPin<NodeId>,
    fixes: Vec<QuickFix>,
    /// The input of the wire's source whose wire, once removed, lets it plug
    /// (`WirePlug::input_to_unplug`).
    unplug: Option<SlotId>,
    /// Opened this frame: the popup is told to open, at the pointer.
    opening: bool,
}

/// The menu of a pin: what splits or recomposes it.
struct PinMenu {
    pin: AnyPin<NodeId>,
    /// Opened this frame: the popup is told to open, at the pointer.
    opening: bool,
}

/// The menu of a UiNode ([`node_menu_items`]).
struct NodeMenu {
    node: NodeId,
    /// Opened this frame: the popup is told to open, at the pointer.
    opening: bool,
}

/// `nodes` of `document` as the canvas shows them: a placement nested in an input - a function
/// picked for it -, or held off the canvas, as what shows it (`Document::outermost_holder`), each
/// once; none for what a Switcher's layer holds, nor for a particle scene's renderer.
pub fn shown_nodes(document: &Document, nodes: &[NodeId]) -> Vec<NodeId> {
    let mut shown: Vec<NodeId> = Vec::new();
    for node in nodes {
        let Some(node) =
            (document.outermost_holder(*node).node()).filter(|node| document.node(*node).is_some())
        else {
            continue;
        };
        if !shown.contains(&node) {
            shown.push(node);
        }
    }
    shown
}

/// How the canvas looks in `theme`.
pub fn canvas_style(theme: Theme) -> CanvasStyle {
    let palette = theme.palette();
    let mut style = v1_style(&palette);
    if theme == Theme::Light {
        // An unbound pin is white: the outline keeps it on the light canvas.
        style.pin_stroke = Stroke::new(1.0, palette.text);
    }
    style
}

impl NodeGraphState {
    /// Starts empty - right-clicking the canvas, or dropping a wire in empty
    /// space, is how UiNodes are added.
    pub fn new() -> Self {
        Self {
            canvas: Canvas::new(),
            grid_selection: None,
            style: canvas_style(Theme::default()),
            theme: Theme::default(),
            last_single_selection: None,
            picked_output: None,
            #[cfg(test)]
            rendered_in_tests: None,
            shown: None,
            stashed: BTreeMap::new(),
            renaming: None,
            pin_menu: None,
            node_menu: None,
            update_menu: None,
            quick_fix_menu: None,
            grid: GridView::default(),
        }
    }

    /// The canvas's look and the type colours, for `theme`.
    pub fn set_theme(&mut self, theme: Theme) {
        self.style = canvas_style(theme);
        self.theme = theme;
    }

    /// The scene the canvas shows: the one last shown while it exists, the
    /// first one otherwise. `None` only while the project has no scene.
    pub fn shown_scene(&self, document: &Document) -> Option<SceneId> {
        self.shown
            .filter(|shown| {
                document.scene_graph(*shown).is_some() || document.switcher(*shown).is_some()
            })
            .or_else(|| document.viewed_scenes().next().map(|(id, _)| id))
    }

    /// The graph of the scene the canvas shows.
    pub fn shown_graph<'a>(
        &self,
        document: &'a Document,
    ) -> Option<&'a Graph<ProjectedNode, NodeId>> {
        document.scene_graph(self.shown_scene(document)?)
    }

    /// Shows `scene`, keeping the view of the one shown until now.
    pub fn show_scene(&mut self, scene: SceneId) {
        if self.shown == Some(scene) {
            return;
        }
        let view = self.stashed.remove(&scene).unwrap_or_default();
        let previous = SceneView {
            canvas: std::mem::replace(&mut self.canvas, view.canvas),
            grid_selection: std::mem::replace(&mut self.grid_selection, view.grid_selection),
            last_single_selection: std::mem::replace(
                &mut self.last_single_selection,
                view.last_single_selection,
            ),
            picked_output: std::mem::replace(&mut self.picked_output, view.picked_output),
        };
        if let Some(shown) = self.shown.replace(scene) {
            self.stashed.insert(shown, previous);
        }
    }

    /// The UiNode the preview renders: [`Self::previewed_output`]'s, or in a
    /// test the one `render_in_tests` picked while it is shown.
    pub fn rendered_ui_node(&self, document: &Document) -> Option<NodeId> {
        #[cfg(test)]
        if let Some(node) = (self.rendered_in_tests).filter(|node| {
            self.shown_graph(document)
                .is_some_and(|graph| graph.contains(*node))
        }) {
            return Some(node);
        }
        self.previewed_output(document).map(|output| output.node)
    }

    /// Renders `node`, of the shown scene, in place of the scene's output;
    /// the output again for `None`.
    #[cfg(test)]
    pub fn render_in_tests(&mut self, node: Option<NodeId>) {
        self.rendered_in_tests = node;
    }

    /// The Output UiNode of the shown scene the preview renders: the one
    /// picked in the Preview tab, else the scene's first output. `None` for
    /// a scene with none: the preview shows a hint, never a UiNode of its own
    /// choosing. Derived, so it cannot dangle.
    pub fn previewed_output(&self, document: &Document) -> Option<OutputUiNode> {
        let outputs = output_ui_nodes(self.shown_graph(document)?);
        let picked = self
            .picked_output
            .as_ref()
            .and_then(|picked| outputs.iter().position(|output| &output.id == picked));
        outputs.into_iter().nth(picked.unwrap_or(0))
    }

    /// The output picked in the Preview tab for `scene`, shown or not;
    /// `None` for its first.
    pub fn picked_output_of(&self, scene: SceneId) -> Option<&SlotId> {
        if self.shown == Some(scene) {
            self.picked_output.as_ref()
        } else {
            self.stashed.get(&scene)?.picked_output.as_ref()
        }
    }

    /// The last UiNode selected on its own, while it is still in the
    /// document.
    pub fn last_single_selection(&self, document: &Document) -> Option<NodeId> {
        self.last_single_selection
            .filter(|node| document.contains(*node))
    }

    /// Kept per scene while another is shown.
    pub fn pick_output(&mut self, output: SlotId) {
        self.picked_output = Some(output);
    }

    pub fn select_only(&mut self, document: &Document, id: NodeId) {
        self.set_selection(document, Selection::of_nodes([id]));
    }

    /// Selects what the canvas shows of `selection`: a placement nested in an input or held off
    /// the canvas is never selected, what shows it is in its place, and a wire touching it is
    /// dropped.
    pub fn set_selection(&mut self, document: &Document, selection: Selection<NodeId>) {
        let is_off_canvas = |node: NodeId| document.outermost_holder(node) != HolderId::Node(node);
        let selection = Selection {
            nodes: (selection.nodes.into_iter())
                .filter_map(|node| document.outermost_holder(node).node())
                .filter(|node| document.node(*node).is_some())
                .collect(),
            wires: (selection.wires.into_iter())
                .filter(|wire| !is_off_canvas(wire.from.node) && !is_off_canvas(wire.to.node))
                .collect(),
        };
        if let Some(&only) = single(&selection.nodes) {
            self.last_single_selection = Some(only);
        }
        self.canvas.set_selection(selection);
    }

    /// Selects nothing, on the canvas or the grid.
    pub fn deselect(&mut self) {
        self.canvas.set_selection(Selection::default());
        self.grid_selection = None;
    }

    /// Shows the Switcher holding `selection` and selects it on its grid.
    pub fn select_in_grid(&mut self, document: &Document, selection: GridSelection) {
        if let Some(scene) = document.scene_of(selection.holder()) {
            self.show_scene(scene);
        }
        self.grid_selection = Some(selection);
    }

    /// What the view of the shown scene selects: on its canvas, or on its grid for a Switcher,
    /// while it is still there.
    pub fn selection(&self, document: &Document) -> ViewSelection<'_> {
        let is_switcher =
            (self.shown_scene(document)).is_some_and(|scene| document.switcher(scene).is_some());
        if !is_switcher {
            return ViewSelection::Canvas(self.canvas.selection());
        }
        ViewSelection::Grid(
            (self.grid_selection).filter(|selected| document.contains(selected.holder())),
        )
    }

    /// The canvas's selection; `None` while the shown scene is a Switcher, which has no canvas.
    pub fn canvas_selection(&self, document: &Document) -> Option<&Selection<NodeId>> {
        match self.selection(document) {
            ViewSelection::Canvas(selection) => Some(selection),
            ViewSelection::Grid(_) => None,
        }
    }

    /// Draws the canvas, or the grid of a Switcher scene, and turns what the user did into
    /// commands. The menu the commands may open is drawn by the app, outside the dock, so it can
    /// be centred on screen.
    #[expect(
        clippy::too_many_arguments,
        reason = "independent handles into the app, not a configuration to bundle"
    )]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        document: &Document,
        origins: &Origins,
        commands: &mut CommandQueue,
        errors: &Errors,
        performance_badges: Option<PerformanceBadges>,
        (switchers_shown, thumbnails): (&SwitchersShown, &mut Thumbnails),
    ) {
        let Some(scene) = self.shown_scene(document) else {
            return;
        };
        self.show_scene(scene);
        scene_bar::show(
            ui,
            document,
            scene,
            &mut self.renaming,
            performance_badges.is_some(),
            commands,
        );
        if let Some(switcher) = document.switcher(scene) {
            let context = GridContext {
                document,
                scene,
                switcher,
                switchers_shown,
                thumbnails,
                selected: self.grid_selection,
                commands,
            };
            if let Some(clicked) = switcher_grid::show(ui, &mut self.grid, context) {
                self.grid_selection = Some(clicked);
            }
            // Delete removes what the grid selects, as it removes what the canvas does.
            let delete =
                [Key::Delete, Key::Backspace].map(|key| Chord::logical(Modifiers::NONE, key));
            if let ViewSelection::Grid(Some(selected)) = self.selection(document)
                && keyboard_is_free(ui.ctx())
                && delete.iter().any(|chord| chord.consume(ui))
            {
                match selected {
                    GridSelection::Clip(clip) => commands.push(RemoveClip { clip }),
                    GridSelection::Layer(layer) => commands.push(RemoveLayer { layer }),
                }
            }
            return;
        }
        let Some(graph) = document.scene_graph(scene) else {
            return;
        };
        let mut content = GraphContent::new(
            document,
            &origins.updates,
            commands,
            errors.node_errors(document),
            shown_nodes(document, &take_highlighted_nodes(ui.ctx())),
            performance_badges,
            self.theme,
        );
        let response = self.canvas.show(ui, graph, &mut content, &self.style);
        if let Some(node) = content.update_menu_requested() {
            self.update_menu = Some(NodeMenu {
                node,
                opening: true,
            });
        }

        for event in response.events {
            match event {
                CanvasEvent::ContextMenuRequested { pos } => {
                    commands.push(commands::nodes_menu::Open {
                        wire: None,
                        at: Some(pos),
                    });
                }
                CanvasEvent::WireDropped { from, pos } => {
                    commands.push(commands::nodes_menu::Open {
                        wire: Some(WireToFit::Dangling(match from {
                            AnyPin::Out(pin) => DanglingWire::FromOutput(pin),
                            AnyPin::In(pin) => DanglingWire::ToInput(pin),
                        })),
                        at: Some(pos),
                    });
                }
                CanvasEvent::WireInsertRequested { wire, pos } => {
                    commands.push(commands::nodes_menu::Open {
                        wire: Some(WireToFit::Between(wire)),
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
                    commands.push(commands::graph::MoveNodeIntoWire {
                        node,
                        wire,
                        input,
                        output,
                    });
                }
                // The drag is written once, where it was dropped: every frame
                // written would stay in the document's history for good, and
                // the canvas draws the UiNodes where they are dragged anyway
                // (`209-Undo Scope and Drag Preview.md`). The entry is closed
                // so the next drag of the same UiNodes is an undo step of its own.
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
                    reconnections,
                } => {
                    commands.push(commands::graph::Delete {
                        nodes,
                        wires,
                        reconnections,
                    });
                }
                // The policy the canvas reports is the one `content` declared,
                // which is `Single` for every input: the command knows. A
                // wire whose types do not plug was only let through to offer
                // what could be inserted on it (`GraphContent::may_connect`).
                CanvasEvent::ConnectRequested { from, to, .. } => {
                    let plug = document.compute_plug(from, to);
                    let unplug = plug.input_to_unplug().cloned();
                    match plug {
                        WirePlug::Refused { fixes, .. }
                            if !fixes.is_empty() || unplug.is_some() =>
                        {
                            self.quick_fix_menu = Some(QuickFixMenu {
                                from,
                                to,
                                fixes,
                                unplug,
                                opening: true,
                            });
                        }
                        WirePlug::Allowed(_)
                        | WirePlug::Bridged { .. }
                        | WirePlug::Refused { .. }
                        | WirePlug::Unknown => {
                            commands.push(commands::graph::Connect {
                                from,
                                to,
                                quick_fix: None,
                            });
                        }
                    }
                }
                CanvasEvent::PinContextMenuRequested { pin } => {
                    if !pin_menu_items(document, pin).is_empty() {
                        self.pin_menu = Some(PinMenu { pin, opening: true });
                    }
                }
                CanvasEvent::NodeContextMenuRequested { node } => {
                    self.node_menu = Some(NodeMenu {
                        node,
                        opening: true,
                    });
                }
                CanvasEvent::NodeDoubleClicked { node } => {
                    commands.push(commands::graph::ConnectToOutput { node: Some(node) });
                }
                // Selection is view state, read below.
                CanvasEvent::SelectionChanged { .. } => {}
            }
        }
        self.show_pin_menu(ui, document, commands);
        self.show_node_menu(ui, document, commands);
        self.show_update_menu(ui, document, origins, commands);
        self.show_quick_fix_menu(ui, document, commands);

        if let Some(&selected) = single(&self.canvas.selection().nodes) {
            self.last_single_selection = Some(selected);
        }
    }

    /// The menu a right-click on a pin opened, at the pointer, until a click
    /// closes it.
    fn show_pin_menu(&mut self, ui: &Ui, document: &Document, commands: &mut CommandQueue) {
        let Some(menu) = &mut self.pin_menu else {
            return;
        };
        let opening = std::mem::take(&mut menu.opening);
        let (node, side) = match menu.pin {
            AnyPin::In(pin) => (pin.node, Side::Input),
            AnyPin::Out(pin) => (pin.node, Side::Output),
        };
        let items = pin_menu_items(document, menu.pin);
        let shown = egui::Popup::new(
            ui.scope_id().with("pin_menu"),
            ui.ctx().clone(),
            egui::PopupAnchor::PointerFixed,
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .open_memory(opening.then_some(egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            for item in items {
                match item {
                    PinMenuItem::Split(pin) => {
                        if ui.button("Split into members").clicked() {
                            commands.push(commands::graph::SplitPin {
                                node,
                                side,
                                slot: pin,
                            });
                        }
                    }
                    PinMenuItem::Recompose(pin) => {
                        if ui.button(format!("Recompose {pin}")).clicked() {
                            commands.push(commands::graph::RecomposePin {
                                node,
                                side,
                                slot: pin,
                            });
                        }
                    }
                }
            }
        });
        if shown.is_none() {
            self.pin_menu = None;
        }
    }

    /// The menu a right-click on a UiNode opened, at the pointer, until a
    /// click closes it or the UiNode is gone.
    fn show_node_menu(&mut self, ui: &Ui, document: &Document, commands: &mut CommandQueue) {
        let Some(menu) = &mut self.node_menu else {
            return;
        };
        let opening = std::mem::take(&mut menu.opening);
        let id = menu.node;
        let Some(node) = document.node(id) else {
            self.node_menu = None;
            return;
        };
        let shown = egui::Popup::new(
            ui.scope_id().with("node_menu"),
            ui.ctx().clone(),
            egui::PopupAnchor::PointerFixed,
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .open_memory(opening.then_some(egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| node_menu_items(ui, commands, id, &node.payload));
        if shown.is_none() {
            self.node_menu = None;
        }
    }

    /// The menu a UiNode's Update button opened, at the pointer, until a click closes it or
    /// nothing it runs is outdated any more: what to update of the newer version of what it
    /// runs ([`update_menu_items`]).
    fn show_update_menu(
        &mut self,
        ui: &Ui,
        document: &Document,
        origins: &Origins,
        commands: &mut CommandQueue,
    ) {
        let Some(menu) = &mut self.update_menu else {
            return;
        };
        let opening = std::mem::take(&mut menu.opening);
        let id = menu.node;
        let outdated = document.outdated_entries_used_by(id, &origins.updates);
        if outdated.is_empty() {
            self.update_menu = None;
            return;
        }
        let shown = egui::Popup::new(
            ui.scope_id().with("update_menu"),
            ui.ctx().clone(),
            egui::PopupAnchor::PointerFixed,
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .open_memory(opening.then_some(egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| update_menu_items(ui, document, commands, id, &outdated));
        if shown.is_none() {
            self.update_menu = None;
        }
    }

    /// The UiNodes that could be inserted on the wire just dropped, at the pointer,
    /// until a click closes it: each issues `graph.connect` with it as the
    /// fix, greyed while this version has no scene for it. Or the input of
    /// its source to unplug, which removes the wire into it and connects, in
    /// one undo entry.
    fn show_quick_fix_menu(&mut self, ui: &Ui, document: &Document, commands: &mut CommandQueue) {
        let Some(menu) = &mut self.quick_fix_menu else {
            return;
        };
        let opening = std::mem::take(&mut menu.opening);
        let (from, to) = (menu.from, menu.to);
        let fixes = menu.fixes.clone();
        let unplug = menu.unplug.clone();
        let shown = egui::Popup::new(
            ui.scope_id().with("quick_fix_menu"),
            ui.ctx().clone(),
            egui::PopupAnchor::PointerFixed,
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .open_memory(opening.then_some(egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            if let Some(input) = unplug {
                if ui.button(format!("Unplug `{input}` and connect")).clicked() {
                    commands.push(commands::history::Batch {
                        label: format!("Unplug {input} and connect"),
                        commands: vec![
                            Box::new(commands::graph::Delete::unplugging(
                                document, from.node, &input,
                            )),
                            Box::new(commands::graph::Connect {
                                from,
                                to,
                                quick_fix: None,
                            }),
                        ],
                    });
                }
                if fixes.is_empty() {
                    return;
                }
            }
            ui.label("These types do not plug. Insert:");
            for quick_fix in fixes {
                let enabled = Enabled::when(
                    coollab_formats::scene_for_quick_fix(quick_fix).is_some(),
                    "not in this version yet",
                );
                let item = egui::Button::new(utils::capitalized(quick_fix.label()));
                if widgets::add_enabled(ui, enabled, item).clicked() {
                    commands.push(commands::graph::Connect {
                        from,
                        to,
                        quick_fix: Some(quick_fix),
                    });
                }
            }
        });
        if shown.is_none() {
            self.quick_fix_menu = None;
        }
    }

    /// Arrow keys nudge the selection. Every repeat is a command; they
    /// coalesce into one undo entry, which the key's release closes. Nothing
    /// happens unless the keyboard is free, nor on a Switcher's grid.
    pub fn issue_nudge_commands(&self, ui: &Ui, document: &Document, commands: &mut CommandQueue) {
        /// How far one arrow-key press nudges the selected UiNodes, in graph units.
        const NUDGE: f32 = 10.0;

        if !keyboard_is_free(ui.ctx()) {
            return;
        }
        let Some(selection) = self.canvas_selection(document) else {
            return;
        };
        let selection = &selection.nodes;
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
    /// whole without losing the selection. Only while the keyboard is free, and a canvas is shown.
    pub fn issue_view_commands(&self, ui: &Ui, document: &Document, commands: &mut CommandQueue) {
        if !keyboard_is_free(ui.ctx()) {
            return;
        }
        let Some(selection) = self.canvas_selection(document) else {
            return;
        };
        let target = if Chord::logical(Modifiers::NONE, Key::Home).consume(ui) {
            Some(commands::canvas::FocusTarget::All)
        } else if Chord::logical(Modifiers::NONE, Key::F).consume(ui) {
            Some(if selection.nodes.is_empty() {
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
    /// shown scene, and only while the keyboard is free and a canvas is shown. A paste lands under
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
        let Some(selection) = self.canvas_selection(document) else {
            return;
        };
        let selection = &selection.nodes;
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
        // A Switcher's grid takes what is dropped on its cells itself.
        let at = (self.canvas.hovered().pos).filter(|_| document.scene_graph(scene).is_some());
        if let Some(at) = at
            && ui.input(|input| input.pointer.any_released())
            && let Some(placing) = egui::DragAndDrop::take_payload::<Placing>(ui.ctx())
        {
            commands.push(commands::graph::AddNode {
                placing: (*placing).clone(),
                place_at: PlaceAt::Free {
                    scene,
                    top_left: at,
                },
                input: None,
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
                place_at: at.map(|at| PlaceAt::Free {
                    scene,
                    top_left: at,
                }),
            });
        }
    }
}

/// The menu of the UiNode `id`: enabling or disabling a rule,
/// a Table of particles or a pack, converting a Value into an Input or back.
fn node_menu_items(ui: &mut Ui, commands: &mut CommandQueue, id: NodeId, node: &ProjectedNode) {
    let mut enabled = node.node.enabled();
    if node.derived().may_be_disabled() && ui.checkbox(&mut enabled, "Enabled").changed() {
        commands.push(commands::graph::SetEnabled { node: id, enabled });
    }
    match node.node.kind() {
        UiNodeKind::Value(_) => {
            if ui.button("Convert to input").clicked() {
                commands.push(commands::graph::ConvertToInput { node: Some(id) });
            }
        }
        UiNodeKind::Input(input) if input.takes_a_value() => {
            if ui.button("Convert to local value").clicked() {
                commands.push(commands::graph::ConvertToLocalValue { node: Some(id) });
            }
        }
        UiNodeKind::Input(_)
        | UiNodeKind::Placement { .. }
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::TableOfParticles(_) => {}
    }
}

/// The menu of updates of the UiNode `id`, which runs the `outdated` entries: updating them for
/// every UiNode running them, or for this one alone - its entries splitting from the others'
/// (`312-Project Copy Dependencies.md`).
fn update_menu_items(
    ui: &mut Ui,
    document: &Document,
    commands: &mut CommandQueue,
    id: NodeId,
    outdated: &[SceneId],
) {
    let using = document.nodes_using_any(outdated);
    let is_shared = using.iter().any(|node| *node != id);
    let all = |action: &str| match using.len() {
        0 | 1 => action.to_owned(),
        count => format!("{action} all {count} nodes"),
    };
    if ui
        .button(all("Update"))
        .on_hover_text("Every node running what this one runs takes its newer version")
        .clicked()
    {
        commands.push(commands::graph::UpdateAllNodes { node: id });
    }
    if is_shared
        && ui
            .button("Update only this one")
            .on_hover_text("This node takes the newer version; the others keep the one they run")
            .clicked()
    {
        commands.push(commands::graph::UpdateOnlyNode { node: id });
    }
}

/// What the menu of a pin offers.
enum PinMenuItem {
    Split(SlotPath),
    Recompose(SlotPath),
}

/// A Bundle pin splits, or recomposes once split; a member's pin
/// recomposes the Bundle holding it. Empty for a pin with none of these.
fn pin_menu_items(document: &Document, pin: AnyPin<NodeId>) -> Vec<PinMenuItem> {
    let items = match pin {
        AnyPin::In(pin) => document
            .node(pin.node)
            .and_then(|node| node.payload.derived().input_pin(pin.input))
            .map(menu_items_of),
        AnyPin::Out(pin) => document
            .node(pin.node)
            .and_then(|node| node.payload.derived().output_pin(pin.output))
            .map(menu_items_of),
    };
    items.unwrap_or_default()
}

fn menu_items_of<Id>(drawn: &Pin<Id>) -> Vec<PinMenuItem> {
    let mut items = Vec::new();
    if matches!(drawn.slot_type, SlotType::Bundle { .. }) {
        items.push(match drawn.kind {
            PinKind::Split => PinMenuItem::Recompose(drawn.path.clone()),
            PinKind::Plain | PinKind::Inherited => PinMenuItem::Split(drawn.path.clone()),
        });
    }
    if let Some(parent) = drawn.path.parent() {
        items.push(PinMenuItem::Recompose(parent));
    }
    items
}

/// The one element of a set, if it has exactly one.
fn single<T: Ord>(set: &BTreeSet<T>) -> Option<&T> {
    if set.len() == 1 { set.first() } else { None }
}

/// The nodes menu is open, and this is where what the user picks goes.
#[derive(Clone, Copy, PartialEq)]
pub enum NodesMenuRequest {
    /// A UiNode, on a canvas.
    Canvas(PlaceAt),
    /// A clip, filling an empty cell of the Switcher `scene`: only the scenes giving an image are
    /// offered.
    Cell { scene: SceneId, cell: GridCell },
}

impl NodesMenuRequest {
    /// The scene what is picked goes in; `None` when what it names is gone.
    pub fn scene(&self, document: &Document) -> Option<SceneId> {
        match self {
            NodesMenuRequest::Canvas(place_at) => place_at.scene(document),
            NodesMenuRequest::Cell { scene, .. } => {
                document.contains_scene(*scene).then_some(*scene)
            }
        }
    }

    /// The wire what is picked is wired to; `None` for a free UiNode and a clip.
    pub fn wire(&self) -> Option<WireToFit> {
        match self {
            NodesMenuRequest::Canvas(place_at) => place_at.wire(),
            NodesMenuRequest::Cell { .. } => None,
        }
    }
}
