use super::WireRouting;
use egui::{Color32, Margin, Rangef, Stroke, Vec2};

/// Everything about how a canvas looks. Plain fields, so an application
/// builds one from its own theme.
pub struct CanvasStyle {
    pub background: Color32,
    pub grid_spacing: f32,
    /// Width in screen pixels, whatever the zoom.
    pub grid_stroke: Stroke,

    pub node_fill: Color32,
    pub node_stroke: Stroke,
    pub node_rounding: f32,
    /// Spans the node's full width; its top corners follow `node_rounding`.
    pub header_fill: Color32,
    pub header_padding: Margin,
    /// Around the pin rows and body, below the header.
    pub node_padding: Margin,
    /// What a node is laid out against on the frame it first appears, before
    /// its size is known. Content that fills the available width fills this.
    pub default_node_size: Vec2,

    pub pin_size: f32,
    /// Grows the grab area past the drawn pin: grabbing a wire should not be
    /// a precision task.
    pub pin_hit_expansion: f32,
    pub pin_stroke: Stroke,

    pub wire_width: f32,
    pub wire_routing: WireRouting,
    /// Screen pixels a wire's corner arcs may deviate from the true arc.
    pub wire_tolerance: f32,
    /// Graph units either side of a wire within which it counts as hovered.
    pub wire_hit_slack: f32,
    /// The cutting stroke, in screen pixels; its colour also marks the wires
    /// about to be cut.
    pub wire_cut_stroke: Stroke,

    pub zoom_range: Rangef,

    /// The mark on a selected node - drawn on its own rect, centred on its
    /// edge, under its pins - and, behind a selected wire, how far the
    /// outline stands out either side of it.
    pub selection_width: f32,
    pub selection_color: SelectionColor,
    /// Screen pixels, whatever the zoom.
    pub box_select_stroke: Stroke,
    pub box_select_fill: Color32,

    /// Screen pixels within which a dragged node aligns with another.
    pub snap_distance: f32,
    /// Only nodes in view and within this many screen pixels of the dragged
    /// group are candidates to align with, so a busy graph does not snap to
    /// everything.
    pub snap_search_distance: f32,
    pub snap_to_grid: bool,
    /// Drawn between the two aligned nodes. Screen pixels, whatever the zoom.
    pub snap_guide_stroke: Stroke,

    /// Dragging within this many screen pixels of the panel's edge pans the
    /// view, at up to `edge_pan_speed` screen pixels per second at the edge
    /// itself.
    pub edge_pan_margin: f32,
    pub edge_pan_speed: f32,

    /// The text on a wire (`NodeContent::wire_badge`), in graph units.
    pub wire_badge_text_size: f32,
    pub wire_badge_text_color: Color32,
    pub wire_badge_fill: Color32,
    /// Graph units between a wire's input pin and its badge.
    pub wire_badge_offset: f32,
    /// Around the badge's text, horizontally and vertically, in multiples
    /// of its size.
    pub wire_badge_padding: Vec2,
    /// The badge's outline, in the wire's colour, in graph units.
    pub wire_badge_stroke_width: f32,

    /// How much a pin a dragged wire may land on grows, as a share of its
    /// size, and the one it would land on.
    pub drop_target_growth: f32,
    pub landing_growth: f32,

    /// The `+` shown on a hovered wire, in graph units.
    pub insert_button_size: f32,
    pub insert_button_fill: Color32,
    /// Graph units kept clear on either side of a node inserted into a wire,
    /// when the nodes downstream slide apart to make room.
    pub auto_offset_margin: f32,
}

/// How a pin is drawn: a shape the application gives meaning to (what kind
/// of thing flows through it, say).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinShape {
    Circle,
    Square,
    /// A square on its corner.
    Diamond,
    /// A square with another behind it, as cards stacked.
    Stack,
    /// A triangle pointing along the flow, to the right, on an input as on an output.
    Arrow,
}

/// What colour marks a selected node or wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionColor {
    /// The same colour whatever is selected.
    Fixed(Color32),
    /// The selected thing's own colour: a node's header, a wire's own colour
    /// lightened - a wire outlined in exactly its own colour would read as
    /// merely thicker.
    Own,
}

/// A stroke whose width is given in screen pixels, made `zoom`-independent
/// for drawing in graph space.
pub(super) fn screen_stroke(stroke: Stroke, zoom: f32) -> Stroke {
    Stroke::new(stroke.width / zoom, stroke.color)
}

impl Default for CanvasStyle {
    fn default() -> Self {
        Self {
            background: Color32::from_gray(28),
            grid_spacing: 50.0,
            grid_stroke: Stroke::new(1.0, Color32::from_gray(44)),

            node_fill: Color32::from_gray(60),
            node_stroke: Stroke::NONE,
            node_rounding: 4.0,
            header_fill: Color32::from_gray(80),
            header_padding: Margin::symmetric(6, 4),
            node_padding: Margin::same(6),
            default_node_size: Vec2::new(150.0, 60.0),

            pin_size: 8.0,
            pin_hit_expansion: 6.0,
            pin_stroke: Stroke::NONE,

            wire_width: 2.0,
            wire_routing: WireRouting::default(),
            wire_tolerance: 0.3,
            wire_hit_slack: 6.0,
            wire_cut_stroke: Stroke::new(2.0, Color32::from_rgb(230, 70, 60)),

            zoom_range: Rangef::new(0.1, 3.0),

            selection_width: 3.0,
            selection_color: SelectionColor::Fixed(Color32::from_gray(220)),
            box_select_stroke: Stroke::new(1.0, Color32::from_gray(200)),
            box_select_fill: Color32::from_rgba_unmultiplied(200, 200, 200, 30),

            snap_distance: 8.0,
            snap_search_distance: 250.0,
            snap_to_grid: false,
            snap_guide_stroke: Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 160, 60, 90)),

            edge_pan_margin: 40.0,
            edge_pan_speed: 800.0,

            wire_badge_text_size: 10.0,
            wire_badge_text_color: Color32::from_gray(220),
            wire_badge_fill: Color32::from_gray(45),
            wire_badge_offset: 28.0,
            wire_badge_padding: Vec2::new(1.0, 0.4),
            wire_badge_stroke_width: 1.0,

            drop_target_growth: 0.15,
            landing_growth: 0.35,

            insert_button_size: 14.0,
            insert_button_fill: Color32::from_gray(90),
            auto_offset_margin: 24.0,
        }
    }
}
