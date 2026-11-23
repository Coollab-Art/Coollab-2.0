use crate::theme::{self, Palette};
use egui::{Color32, Margin, Stroke, Vec2};
use egui_noodle::{CanvasStyle, PinShape, SelectionColor};

/// Inspired by Coollab v1's `style.json` and `color_config.json` for
/// spacing/rounding values, but with the node/canvas contrast inverted: v1
/// used darker-than-canvas nodes (which worked in imgui's flatter pipeline),
/// whereas egui reads better with lighter cards floating over a darker canvas.
pub(super) fn v1_style(palette: &Palette) -> CanvasStyle {
    // v1 ImNodes NodePadding (6.4 px). egui::Margin is integer.
    const NODE_PADDING: i8 = 6;
    // v1 ImNodes NodeRounding = 1.6, WindowRounding = 1. We round up slightly.
    const NODE_ROUNDING: f32 = 4.0;
    // v1 ImNodes SelectedNodeBorderWidth = 4.8. We ease it for egui legibility.
    const SELECTED_BORDER_WIDTH: f32 = 3.0;
    // A muted steel blue, distinct from the greys of the body and canvas.
    const HEADER_FILL: Color32 = Color32::from_rgb(58, 92, 120);

    CanvasStyle {
        // Canvas background - the darkest surface, nodes float above it.
        background: palette.background,
        grid_spacing: 50.0,
        // Grid lines: subtle bright tint.
        grid_stroke: Stroke::new(1.0, theme::with_alpha(palette.bright, 0.35)),

        // Node body: lighter than the canvas so it reads as a floating card.
        // No stroke - at fractional zooms a 1px stroke rounds to a different
        // pixel position than the header fill, producing a visible gap between
        // the two and mismatched corners where the stroke's curve meets the
        // header's straight top edge.
        //
        // No drop shadow either:
        //   - egui renders shadows via a CPU-rasterised blurred rect per node,
        //     so cost scales linearly and becomes noticeable during drag with
        //     100+ nodes on screen.
        //   - The shadow is bound to the node frame, but the selection halo sits
        //     on the node's edge; the shadow was clipped awkwardly inside it.
        // The medium-on-background color contrast already provides enough
        // definition. Revisit with a cheaper "depth" cue (e.g. a 1px top
        // highlight) if the nodes start feeling too flat.
        node_fill: palette.medium,
        node_stroke: Stroke::NONE,
        node_rounding: NODE_ROUNDING,
        // Header: a colour of its own so the grab zone reads at a glance.
        // TODO(Editor) every header takes its UiNode's family colour
        // (`type_colors`); until then one fill, which competes with some pin
        // colours.
        header_fill: HEADER_FILL,
        header_padding: Margin {
            left: NODE_PADDING,
            right: NODE_PADDING,
            top: NODE_PADDING,
            bottom: NODE_PADDING / 2,
        },
        node_padding: Margin::same(NODE_PADDING),
        default_node_size: Vec2::new(150.0, 60.0),

        // Pins: small circles sitting on the node edge so labels inside the
        // frame never overlap the pin. The hit area is grown well past the
        // shape - grabbing a wire is a precision task, and an 8px circle is a
        // needlessly small target. See `174-Node Graph Navigation.md`.
        pin_shape: PinShape::Circle,
        pin_size: 8.0,
        pin_hit_expansion: 6.0,
        pin_stroke: Stroke::NONE,

        // Wires: thin, coloured by their pins so typed pins carry their colour
        // onto the wire.
        wire_width: 2.0,

        // Selection: a stroke on the node's own rect and corner radius, centred
        // on its edge. The inner half overlays the node's AA edge pixels, the
        // outer half is the visible halo - no two-shape boundary to produce a
        // gap at the rounded corners.
        // Selected things are marked in their own colour rather than one
        // canvas-wide colour: a node takes its header's, a wire its own. Once
        // headers are coloured per category, the mark carries that category.
        selection_width: SELECTED_BORDER_WIDTH,
        selection_color: SelectionColor::Own,
        box_select_stroke: Stroke::new(1.0, palette.bright),
        box_select_fill: theme::with_alpha(palette.bright, 0.12),

        // Faint: the guide is a hint, the snap itself is the feedback.
        snap_guide_stroke: Stroke::new(1.0, theme::with_alpha(palette.accent, 0.4)),
        wire_cut_stroke: Stroke::new(2.0, palette.error),

        // A wire's badge and `+` read as the body of a UiNode does.
        wire_badge_text_color: palette.text,
        wire_badge_fill: palette.medium,
        insert_button_fill: palette.bright,

        ..CanvasStyle::default()
    }
}
