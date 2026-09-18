use crate::theme::{self, Palette};
use compiler::isf::{Metadata, VariableBlueprint};
use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary};
use compiler_frontend::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use egui::{Color32, CornerRadius, Frame, Margin, Pos2, Stroke, Ui, Vec2};
use egui_snarl::{
    InPin, NodeId, OutPin, Snarl,
    ui::{
        BackgroundPattern, Grid, NodeLayout, NodeLayoutKind, PinInfo, PinPlacement, PinShape,
        SelectionStyle, SnarlStyle, SnarlViewer, SnarlWidget, WireStyle,
    },
};
use utils::{Error, Result};

/// Palette used for switcher card accents. Borrowed from the Dioxus editor's
/// `graph.rs` node-color list so the two editors feel consistent.
const CARD_COLORS: &[Color32] = &[
    Color32::from_rgb(0x4a, 0x9e, 0xff),
    Color32::from_rgb(0xff, 0x9f, 0x43),
    Color32::from_rgb(0xee, 0x5a, 0x24),
    Color32::from_rgb(0x10, 0xac, 0x84),
    Color32::from_rgb(0x6c, 0x5c, 0xe7),
    Color32::from_rgb(0xfd, 0x79, 0xa8),
    Color32::from_rgb(0x00, 0xce, 0xc9),
    Color32::from_rgb(0xe1, 0x70, 0x55),
    Color32::from_rgb(0x09, 0x84, 0xe3),
    Color32::from_rgb(0xd6, 0x30, 0x31),
];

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
    /// Starts empty - right-clicking the canvas is how nodes are added.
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

    /// Place a node and make it what the preview renders.
    pub fn insert_node(&mut self, position: Pos2, definition: NodeDefinitionId) {
        let node = self
            .snarl
            .insert_node(position, GraphNode::Classical(ClassicalNode { definition }));
        self.preview_root = Some(node);
        self.is_dirty = true;
    }

    /// Draws the canvas. Returns where the user asked for the nodes menu, in
    /// graph space - the menu itself is drawn by the app, outside the dock, so
    /// it can be centred on screen rather than living in snarl's transformed
    /// sublayer.
    pub fn show(&mut self, ui: &mut Ui, library: &NodesLibrary) -> Option<Pos2> {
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

/// Inspired by Coollab v1's `style.json` and `color_config.json` for
/// spacing/rounding/wire values, but with the node/canvas contrast inverted:
/// v1 used darker-than-canvas nodes (which worked in imgui's flatter pipeline),
/// whereas egui-snarl reads better with lighter cards floating over a darker canvas.
fn v1_style(palette: &Palette) -> SnarlStyle {
    // v1 ImNodes NodePadding (6.4 px). egui::Margin is integer.
    const NODE_PADDING: i8 = 6;
    // v1 ImNodes NodeRounding = 1.6, WindowRounding = 1. We round up slightly.
    const NODE_ROUNDING: u8 = 4;
    // v1 ImNodes SelectedNodeBorderWidth = 4.8. We ease it for egui legibility.
    const SELECTED_BORDER_WIDTH: f32 = 3.0;
    // v1 ImNodes LinkStrength = 100 (bezier "pull" that shapes the curve).
    const WIRE_FRAME_SIZE: f32 = 100.0;

    // Node body: lighter than the canvas so it reads as a floating card.
    // No stroke - at fractional zooms a 1px stroke rounds to a different pixel
    // position than the header fill, producing a visible gap between the two
    // and mismatched corners where the stroke's curve meets the header's
    // straight top edge.
    //
    // No drop shadow either:
    //   - egui renders shadows via a CPU-rasterised blurred rect per node, so
    //     cost scales linearly and becomes noticeable during drag with 100+
    //     nodes on screen.
    //   - The shadow is bound to the node frame, but the selection halo sits
    //     *behind* the node; when a node is selected, the shadow was clipped
    //     awkwardly inside the halo.
    // The medium-on-background color contrast already provides enough
    // definition. Revisit with a cheaper "depth" cue (e.g. a 1px top
    // highlight) if the nodes start feeling too flat.
    let node_frame = Frame::NONE
        .fill(palette.medium)
        .corner_radius(CornerRadius::same(NODE_ROUNDING))
        .inner_margin(Margin::same(NODE_PADDING));

    // Header: one step brighter than the body so the grab zone reads clearly.
    // Snarl positions the header at `node_rect + header_frame.total_margin()`,
    // where `node_rect` is already *inside* `node_frame.inner_margin`. So to
    // pull the header fill out to the node's outer edge, the header's
    // `total_margin` must equal `node_frame.inner_margin` on left/right/top.
    // We put those values in `inner_margin` (outer defaults to 0), which
    // simultaneously gives the title text its own content padding.
    let header_frame = Frame::NONE
        .fill(palette.bright)
        .corner_radius(CornerRadius {
            nw: NODE_ROUNDING,
            ne: NODE_ROUNDING,
            sw: 0,
            se: 0,
        })
        .inner_margin(Margin {
            left: NODE_PADDING,
            right: NODE_PADDING,
            top: NODE_PADDING,
            bottom: NODE_PADDING / 2,
        });

    // Canvas background - the darkest surface, nodes float above it.
    let bg_frame = Frame::NONE.fill(palette.background);

    // Grid lines: subtle bright tint.
    let grid_stroke = Stroke::new(1.0_f32, theme::with_alpha(palette.bright, 0.35));

    SnarlStyle {
        node_frame: Some(node_frame),
        header_frame: Some(header_frame),
        bg_frame: Some(bg_frame),
        bg_pattern: Some(BackgroundPattern::Grid(Grid::new(Vec2::splat(50.0), 0.0))),
        bg_pattern_stroke: Some(grid_stroke),

        // Pins: small squares sitting just outside the node edge so labels
        // inside the frame never overlap the pin or its output text.
        pin_shape: Some(PinShape::Square),
        pin_size: Some(8.0),
        pin_stroke: Some(Stroke::NONE),
        pin_placement: Some(PinPlacement::Edge),

        // Wires: thin bezier. Color comes from per-pin `PinInfo::with_fill` in
        // show_input / show_output, so typed pins carry their colour onto the wire.
        wire_width: Some(2.0),
        wire_frame_size: Some(WIRE_FRAME_SIZE),
        wire_style: Some(WireStyle::Bezier5),

        // Selection: stroke-only indicator, drawn *on top of* the node in the
        // snarl fork using the node's exact rect and corner radius with
        // `StrokeKind::Middle`. The inner half of the stroke overlays the
        // node's AA edge pixels, the outer half is the visible halo - no
        // two-shape boundary to produce a gap at the rounded corners.
        //
        // `margin`, `rounding`, and `fill` are ignored by our fork (the fork
        // derives geometry from the node itself); only `stroke` matters here.
        select_style: Some(SelectionStyle {
            margin: Margin::ZERO,
            rounding: CornerRadius::ZERO,
            fill: Color32::TRANSPARENT,
            stroke: Stroke::new(SELECTED_BORDER_WIDTH, palette.bright),
        }),

        collapsible: Some(true),

        ..SnarlStyle::new()
    }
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

pub struct SwitcherNode {
    pub active_index: usize,
    pub cards: Vec<SwitcherCard>,
}

impl SwitcherNode {
    #[allow(dead_code)] // See `GraphNode::Switcher`.
    fn with_placeholder_cards(count: usize) -> Self {
        let cards = (0..count)
            .map(|i| SwitcherCard {
                title: format!("Scene {}", i + 1),
                accent_color: CARD_COLORS[i % CARD_COLORS.len()],
                thumbnail: None,
            })
            .collect();
        Self {
            active_index: 0,
            cards,
        }
    }
}

pub struct SwitcherCard {
    pub title: String,
    pub accent_color: Color32,
    /// `None` renders a solid-fill placeholder - real thumbnails will come when
    /// we hook this node up to the rendering pipeline.
    // TODO(Editor) render live previews here once the graph is wired to the runtime.
    pub thumbnail: Option<egui::TextureHandle>,
}

struct GraphViewer<'a> {
    library: &'a NodesLibrary,
    /// How far the hosting panel moved since the last frame. See `NodeGraphState::show`.
    viewport_shift: Vec2,
    /// Where the user right-clicked the canvas, in graph space.
    menu_request: &'a mut Option<Pos2>,
    /// Set when an edit invalidates the compiled graph.
    edited: &'a mut bool,
}

impl<'a> SnarlViewer<GraphNode> for GraphViewer<'a> {
    fn current_transform(
        &mut self,
        to_global: &mut egui::emath::TSTransform,
        _snarl: &mut Snarl<GraphNode>,
    ) {
        to_global.translation += self.viewport_shift;
    }

    fn has_graph_menu(&mut self, _pos: Pos2, _snarl: &mut Snarl<GraphNode>) -> bool {
        true
    }

    /// Snarl only offers this on empty canvas, which is the filtering we want -
    /// so we take the position it hands us and close immediately. The menu is
    /// drawn by the app, centred on screen, rather than in this context menu:
    /// a popup here would live in snarl's transformed sublayer. Nothing is
    /// painted before closing, so there is no visible flash.
    /// See `173-Editor Graph Preview.md` and `172-Editor UI Libraries.md`.
    fn show_graph_menu(&mut self, pos: Pos2, ui: &mut Ui, _snarl: &mut Snarl<GraphNode>) {
        *self.menu_request = Some(pos);
        ui.close();
    }

    fn connect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<GraphNode>) {
        snarl.connect(from.id, to.id);
        *self.edited = true;
    }

    fn disconnect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<GraphNode>) {
        snarl.disconnect(from.id, to.id);
        *self.edited = true;
    }

    fn drop_inputs(&mut self, pin: &InPin, snarl: &mut Snarl<GraphNode>) {
        *self.edited |= snarl.drop_inputs(pin.id) > 0;
    }

    fn drop_outputs(&mut self, pin: &OutPin, snarl: &mut Snarl<GraphNode>) {
        *self.edited |= snarl.drop_outputs(pin.id) > 0;
    }

    fn title(&mut self, node: &GraphNode) -> String {
        match node {
            GraphNode::Classical(classical) => {
                if self.library.find(&classical.definition).is_some() {
                    classical.definition.name.clone()
                } else {
                    format!("{} (missing)", classical.definition.name)
                }
            }
            GraphNode::Switcher(_) => "Switcher".to_owned(),
        }
    }

    fn node_layout(
        &mut self,
        default: NodeLayout,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        snarl: &Snarl<GraphNode>,
    ) -> NodeLayout {
        // Classical nodes have a tall list of inputs and one output - Coil
        // (horizontal: in | body | out) reads best. The switcher has a wide
        // thumbnail row body, so Sandwich (stacked vertically) avoids the
        // body colliding with the output-pin column.
        match &snarl[node] {
            GraphNode::Classical(_) => default,
            GraphNode::Switcher(_) => NodeLayout {
                kind: NodeLayoutKind::Sandwich,
                ..default
            },
        }
    }

    fn show_header(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<GraphNode>,
    ) {
        // Default `show_header` calls `ui.label(...)`, which in recent egui is
        // selectable and swallows the drag. Use a non-selectable label so the
        // header remains grabbable for dragging the node.
        let title = self.title(&snarl[node]);
        ui.add(egui::Label::new(title).selectable(false));
    }

    fn inputs(&mut self, node: &GraphNode) -> usize {
        match node {
            GraphNode::Classical(classical) => {
                connectable_inputs(self.library, &classical.definition).len()
            }
            GraphNode::Switcher(_) => 0,
        }
    }

    fn outputs(&mut self, node: &GraphNode) -> usize {
        match node {
            // Every ISF node produces exactly one output image.
            GraphNode::Classical(_) => 1,
            GraphNode::Switcher(_) => 1,
        }
    }

    fn show_input(
        &mut self,
        pin: &InPin,
        ui: &mut Ui,
        snarl: &mut Snarl<GraphNode>,
    ) -> impl egui_snarl::ui::SnarlPin + 'static {
        let GraphNode::Classical(classical) = &snarl[pin.id.node] else {
            return PinInfo::circle();
        };
        let inputs = connectable_inputs(self.library, &classical.definition);
        let Some(blueprint) = inputs.get(pin.id.input) else {
            return PinInfo::circle();
        };
        let label = blueprint.LABEL.as_deref().unwrap_or(&blueprint.NAME);
        ui.add(egui::Label::new(label).selectable(false));
        PinInfo::circle().with_fill(pin_color_for(&blueprint.metadata))
    }

    fn show_output(
        &mut self,
        pin: &OutPin,
        ui: &mut Ui,
        snarl: &mut Snarl<GraphNode>,
    ) -> impl egui_snarl::ui::SnarlPin + 'static {
        let node = &snarl[pin.id.node];
        match node {
            GraphNode::Classical(_) | GraphNode::Switcher(_) => {
                // Both node kinds currently emit an image.
                ui.add(egui::Label::new("image").selectable(false));
                PinInfo::circle().with_fill(IMAGE_PIN_COLOR)
            }
        }
    }

    fn has_body(&mut self, node: &GraphNode) -> bool {
        match node {
            GraphNode::Classical(_) => false,
            GraphNode::Switcher(_) => true,
        }
    }

    fn show_body(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<GraphNode>,
    ) {
        let library = self.library;
        let GraphNode::Switcher(switcher) = &mut snarl[node] else {
            return;
        };
        draw_switcher_body(ui, switcher, node, library);
    }
}

const IMAGE_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0xb0);
const FLOAT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0x00);
const BOOL_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0xb0, 0x00);
const LONG_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x70, 0x00);
const POINT2D_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0x70, 0xb0);
const COLOR_PIN_COLOR: Color32 = Color32::from_rgb(0xff, 0xa5, 0x00);
const EVENT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
const AUDIO_PIN_COLOR: Color32 = Color32::from_rgb(0x6c, 0x5c, 0xe7);

fn pin_color_for(metadata: &Metadata) -> Color32 {
    match metadata {
        Metadata::Image {} => IMAGE_PIN_COLOR,
        Metadata::Float { .. } => FLOAT_PIN_COLOR,
        Metadata::Bool { .. } => BOOL_PIN_COLOR,
        Metadata::Long { .. } => LONG_PIN_COLOR,
        Metadata::Point2D { .. } => POINT2D_PIN_COLOR,
        Metadata::Color { .. } => COLOR_PIN_COLOR,
        Metadata::Event {} => EVENT_PIN_COLOR,
        Metadata::Audio { .. } | Metadata::AudioFFT { .. } => AUDIO_PIN_COLOR,
    }
}

fn draw_switcher_body(
    ui: &mut Ui,
    switcher: &mut SwitcherNode,
    node_id: NodeId,
    library: &NodesLibrary,
) {
    const CARD_SIZE: f32 = 80.0;
    const PLUS_SIZE: f32 = 32.0;

    // Row of cards. When empty, reserve a card-sized slot so the body still
    // has meaningful height (and the + button has something to anchor to).
    // The outer row is given a hover sense so we can reliably detect the
    // pointer being over it (transform-aware, which a raw
    // `ui.rect_contains_pointer` on snarl's sublayer is not).
    let row = ui.scope_builder(egui::UiBuilder::new().sense(egui::Sense::hover()), |ui| {
        ui.horizontal(|ui| {
            for (index, card) in switcher.cards.iter().enumerate() {
                draw_switcher_card(
                    ui,
                    card,
                    index == switcher.active_index,
                    |clicked_index| switcher.active_index = clicked_index,
                    index,
                );
            }
            if switcher.cards.is_empty() {
                ui.allocate_exact_size(egui::vec2(CARD_SIZE, CARD_SIZE), egui::Sense::hover());
            }
        });
    });
    let body_rect = row.response.rect;

    // Visibility: always when empty, otherwise only while the pointer is over
    // the card row (or over the + button so it doesn't flicker out as the
    // cursor reaches it).
    let show_plus = switcher.cards.is_empty() || row.response.hovered();

    // + button overlaid on the right of the row (floating - no layout reservation).
    let plus_rect = egui::Rect::from_center_size(
        egui::pos2(
            body_rect.max.x - PLUS_SIZE / 2.0 - 4.0,
            body_rect.center().y,
        ),
        egui::vec2(PLUS_SIZE, PLUS_SIZE),
    );
    let plus_id = ui.id().with(("switcher_plus", node_id));
    let plus_response = ui.interact(plus_rect, plus_id, egui::Sense::click());

    // Keep the button visible while the cursor is on it, even if the + sits
    // slightly outside `body_rect`.
    let show_plus = show_plus || plus_response.hovered();

    if show_plus {
        let bg = if plus_response.hovered() {
            Color32::from_rgb(90, 90, 90)
        } else {
            Color32::from_rgb(60, 60, 60)
        };
        let painter = ui.painter();
        painter.rect_filled(plus_rect, 6.0, bg);
        painter.text(
            plus_rect.center(),
            egui::Align2::CENTER_CENTER,
            "+",
            egui::FontId::proportional(22.0),
            Color32::WHITE,
        );
    }

    // Popup: `Popup::from_toggle_button_response` handles open-on-click,
    // close-on-click-outside, and Escape automatically. We only need to close
    // it ourselves after a node is picked.
    //
    // The anchor has to be converted out of snarl's transformed sublayer:
    // popups open on their own, untransformed layer, so an anchor rect left in
    // local coordinates leaves the popup (and its scroll bar) parked in world
    // space while the node pans and zooms away from it. See
    // `172-Editor UI Libraries.md` for why the anchor is corrected rather than
    // the popup being centred on screen.
    let to_global = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let popup_id = ui.id().with(("switcher_add_menu", node_id));
    egui::Popup::from_toggle_button_response(&plus_response)
        .id(popup_id)
        .anchor(to_global * plus_rect)
        .show(|ui| {
            if let Some(id) = crate::nodes_menu::nodes_menu(ui, &library.generators) {
                switcher.cards.push(SwitcherCard {
                    title: id.name.clone(),
                    accent_color: CARD_COLORS[switcher.cards.len() % CARD_COLORS.len()],
                    thumbnail: None,
                });
                egui::Popup::close_id(ui.ctx(), popup_id);
            }
        });
}

fn draw_switcher_card(
    ui: &mut Ui,
    card: &SwitcherCard,
    is_active: bool,
    mut on_click: impl FnMut(usize),
    index: usize,
) {
    const CARD_SIZE: f32 = 80.0;
    const HEADER_HEIGHT: f32 = 14.0;

    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(CARD_SIZE, CARD_SIZE), egui::Sense::click());

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(30, 30, 30));

    let header_rect = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), HEADER_HEIGHT));
    painter.rect_filled(header_rect, 4.0, card.accent_color);

    let thumb_rect =
        egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.min.y + HEADER_HEIGHT), rect.max);
    match &card.thumbnail {
        Some(texture) => {
            let image = egui::Image::from_texture((texture.id(), texture.size_vec2()));
            image.paint_at(ui, thumb_rect);
        }
        None => {
            painter.rect_filled(thumb_rect, 0.0, card.accent_color.gamma_multiply(0.25));
        }
    }

    painter.text(
        rect.center_bottom() - egui::vec2(0.0, 4.0),
        egui::Align2::CENTER_BOTTOM,
        &card.title,
        egui::FontId::proportional(11.0),
        Color32::WHITE,
    );

    if is_active {
        painter.rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(2.0_f32, Color32::WHITE),
            egui::StrokeKind::Inside,
        );
    }

    if response.clicked() {
        on_click(index);
    }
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
    }

    #[test]
    fn an_audio_input_declares_no_pin() {
        assert_eq!(connectable_inputs(&library(), &def_id("post.fs")).len(), 1);
    }

    #[test]
    fn a_wire_translates_to_the_input_it_was_drawn_against() {
        let library = library();
        let mut state = NodeGraphState::new();
        state.insert_node(Pos2::ZERO, def_id("generator.fs"));
        state.insert_node(Pos2::ZERO, def_id("post.fs"));
        let generator = state.snarl.node_ids().next().unwrap().0;
        let post = state.snarl.node_ids().nth(1).unwrap().0;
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

    /// Two instances of one definition must not share a variable-ID scope.
    #[test]
    fn each_placed_node_gets_its_own_instance_label() {
        let library = library();
        let mut state = NodeGraphState::new();
        state.insert_node(Pos2::ZERO, def_id("generator.fs"));
        state.insert_node(Pos2::ZERO, def_id("generator.fs"));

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
        state.insert_node(Pos2::ZERO, def_id("generator.fs"));
        state.snarl.insert_node(
            Pos2::ZERO,
            GraphNode::Switcher(SwitcherNode::with_placeholder_cards(1)),
        );
        assert!(state.to_ui_graph(&library()).is_err());
    }
}
