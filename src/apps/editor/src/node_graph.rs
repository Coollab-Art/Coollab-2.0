use crate::theme::{self, Palette};
use compiler::isf::Metadata;
use compiler_frontend::nodeslib::{NodeDefinitionId, NodesLibrary};
use egui::{Color32, CornerRadius, Frame, Margin, Pos2, Stroke, Ui, Vec2};
use egui_snarl::{
    InPin, NodeId, OutPin, Snarl,
    ui::{
        BackgroundPattern, Grid, NodeLayout, NodeLayoutKind, PinInfo, PinPlacement, PinShape,
        SelectionStyle, SnarlStyle, SnarlViewer, SnarlWidget, WireStyle,
    },
};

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
    /// See `show` for why we track it.
    last_viewport_center: Option<Pos2>,
}

impl NodeGraphState {
    pub fn new_with_demo(library: &NodesLibrary) -> Self {
        let mut snarl = Snarl::new();

        // Pick up to 2 demo classical nodes from the library so the user sees
        // something meaningful on first open.
        let demo_ids = first_two_node_ids(library);
        for (i, id) in demo_ids.into_iter().enumerate() {
            let x = 40.0 + (i as f32) * 240.0;
            snarl.insert_node(
                Pos2::new(x, 40.0),
                GraphNode::Classical(ClassicalNode { definition: id }),
            );
        }

        // One switcher with a handful of placeholder cards.
        snarl.insert_node(
            Pos2::new(40.0, 280.0),
            GraphNode::Switcher(SwitcherNode::with_placeholder_cards(3)),
        );

        Self {
            snarl,
            style: v1_style(&Palette::dark()),
            last_viewport_center: None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, library: &NodesLibrary) {
        // Snarl persists its pan/zoom as a graph-space -> *screen*-space
        // transform, so it is anchored to absolute screen coordinates rather
        // than to the panel it lives in. Move or resize the dock tab and the
        // graph slides out from under the cursor. Track where snarl drew last
        // frame and feed the delta to `current_transform`, which snarl calls
        // after loading the stored transform, so the content stays put
        // relative to its panel.
        //
        // The tracked point is the panel's *centre*, not a corner: the two are
        // equivalent when the panel merely moves, but on a resize a corner
        // glues the graph to that corner and drags whatever you were looking at
        // off toward the opposite one, whereas the centre stays where it is.
        let viewport_center = ui.max_rect().center();
        let viewport_shift = match self.last_viewport_center {
            Some(previous) => viewport_center - previous,
            None => Vec2::ZERO,
        };
        self.last_viewport_center = Some(viewport_center);

        SnarlWidget::new()
            .id(egui::Id::new("coollab_node_graph"))
            .style(self.style)
            .show(
                &mut self.snarl,
                &mut GraphViewer {
                    library,
                    viewport_shift,
                },
                ui,
            );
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

fn first_two_node_ids(library: &NodesLibrary) -> Vec<NodeDefinitionId> {
    let mut ids = Vec::new();
    for tab in library.generators.iter().chain(library.post_process.iter()) {
        for category in &tab.categories {
            for node in &category.nodes {
                ids.push(NodeDefinitionId {
                    tab: tab.name.clone(),
                    category: category.name.clone(),
                    name: node.name.clone(),
                });
                if ids.len() >= 2 {
                    return ids;
                }
            }
        }
    }
    ids
}

pub enum GraphNode {
    /// An ISF node resolved by `NodeDefinitionId` against the `NodesLibrary`.
    Classical(ClassicalNode),
    /// A row of thumbnail cards. User clicks one to make it active.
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
}

impl<'a> SnarlViewer<GraphNode> for GraphViewer<'a> {
    fn current_transform(
        &mut self,
        to_global: &mut egui::emath::TSTransform,
        _snarl: &mut Snarl<GraphNode>,
    ) {
        to_global.translation += self.viewport_shift;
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
        // header remains grabbable for dragging the node. `push_id` keeps the
        // label's widget id stable across egui's two render passes.
        let title = self.title(&snarl[node]);
        ui.push_id(("header_title", node), |ui| {
            ui.add(egui::Label::new(title).selectable(false));
        });
    }

    fn inputs(&mut self, node: &GraphNode) -> usize {
        match node {
            GraphNode::Classical(classical) => self
                .library
                .find(&classical.definition)
                .map(|node_def| node_def.meta.INPUTS.len())
                .unwrap_or(0),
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
        let Some(node_def) = self.library.find(&classical.definition) else {
            return PinInfo::circle();
        };
        let Some(blueprint) = node_def.meta.INPUTS.get(pin.id.input) else {
            return PinInfo::circle();
        };
        let label = blueprint.LABEL.as_deref().unwrap_or(&blueprint.NAME);
        // Stable id_salt so the Label keeps the same widget id across egui's
        // two render passes - otherwise any layout nudge (e.g. the selection
        // border appearing) changes the auto-generated id and egui warns.
        ui.push_id(("input_pin", pin.id.input), |ui| {
            ui.add(egui::Label::new(label).selectable(false));
        });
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
                ui.push_id(("output_pin", pin.id.output), |ui| {
                    ui.add(egui::Label::new("image").selectable(false));
                });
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
    // space while the node pans and zooms away from it.
    let to_global = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let popup_id = ui.id().with(("switcher_add_menu", node_id));
    egui::Popup::from_toggle_button_response(&plus_response)
        .id(popup_id)
        .anchor(to_global * plus_rect)
        .show(|ui| {
            if let Some(id) =
                crate::nodes_menu::nodes_menu(ui, library, crate::nodes_menu::OpKind::Generator)
            {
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
