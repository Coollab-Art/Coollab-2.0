use crate::theme::{self, Palette};
use egui::{Color32, CornerRadius, Frame, Margin, Stroke, Vec2};
use egui_snarl::ui::{
    BackgroundPattern, Grid, PinPlacement, PinShape, SelectionStyle, SnarlStyle, WireStyle,
};

/// Inspired by Coollab v1's `style.json` and `color_config.json` for
/// spacing/rounding/wire values, but with the node/canvas contrast inverted:
/// v1 used darker-than-canvas nodes (which worked in imgui's flatter pipeline),
/// whereas egui-snarl reads better with lighter cards floating over a darker canvas.
pub(super) fn v1_style(palette: &Palette) -> SnarlStyle {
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
        // inside the frame never overlap the pin or its output text. The hit
        // area is grown well past the shape - grabbing a wire is a precision
        // task, and an 8px square is a needlessly small target. Only the
        // interaction rect grows; see `174-Node Graph Navigation.md`.
        pin_shape: Some(PinShape::Square),
        pin_size: Some(8.0),
        pin_hit_expansion: Some(6.0),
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
