use super::{
    CanvasStyle, InputPinLayout, NodeContent, NodeLayout, NodeShape, OutputPinLayout, PinShape,
};
use crate::{AnyPin, NodeIdentifier, PinLook};
use egui::{
    Align, CornerRadius, Frame, Id, Layout, Margin, Rect, Shape, Stroke, StrokeKind, Style,
    TextWrapMode, Ui, UiBuilder, Vec2, emath::TSTransform, epaint::RectShape, pos2,
};

/// Lays out and paints one node into `nodes_ui`, with its top-left at `pos`
/// (graph space), and returns where everything landed, in graph space.
///
/// `nodes_ui` is in graph space scaled by `scale` - see `content_scale` - so
/// text is laid out at the size it is shown at and stays crisp. Every graph
/// length going in is multiplied by `scale`, every rect coming out divided.
///
/// The node's background and its header fill span the node's full width, which
/// is not known until the content is laid out, so both are painted into slots
/// reserved beforehand. The node's marks - its selection outline and its pins -
/// are painted by `draw_marks` once this has returned the geometry they need.
pub(super) fn draw_node<C: NodeContent>(
    nodes_ui: &mut Ui,
    style: &CanvasStyle,
    scale: f32,
    content: &mut C,
    payload: &C::Node,
    placement: NodePlacement<C::Id>,
) -> NodeLayout {
    let NodePlacement {
        id,
        pos,
        known_size,
    } = placement;
    let inputs = content.inputs(payload);
    let outputs = content.outputs(payload);
    let chain_pins = content.chain_pins(payload);
    let header_fill = content.header_color(payload).unwrap_or(style.header_fill);
    let shape = content.shape(payload);

    let to_scaled = TSTransform::from_scaling(scale);
    let max_rect =
        to_scaled * Rect::from_min_size(pos, known_size.unwrap_or(style.default_node_size));
    let mut builder = UiBuilder::new().max_rect(max_rect).id_salt(id);
    if known_size.is_none() {
        builder = builder.sizing_pass();
    }
    let mut node_ui = nodes_ui.new_child(builder);
    scale_style(node_ui.style_mut(), scale);
    // A label that wraps at the previous frame's width could never widen the
    // node; extending lets the node grow to its content.
    node_ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);

    // Background first, header over it, and the content - laid out below, so
    // painted later - over both. The background cannot be a `Frame` fill: a
    // `Frame` reserves its own slot when it is shown, which is after these
    // two, so it would cover the header.
    let background_slot = node_ui.painter().add(Shape::Noop);
    let header_slot = node_ui.painter().add(Shape::Noop);
    let mut header_bottom = max_rect.top();
    let mut input_rows: Vec<Rect> = Vec::with_capacity(inputs.len());
    let mut output_rows: Vec<Rect> = Vec::with_capacity(outputs.len());

    let rounding = scaled_corner_radius(style, scale);
    let header_margin = header_margin(&node_ui, style, shape, scale);
    let frame = Frame::NONE.show(&mut node_ui, |ui| {
        header_bottom = Frame::NONE
            .inner_margin(header_margin)
            .show(ui, |ui| {
                // Its text reads on the header's fill, whatever the theme.
                ui.visuals_mut().override_text_color = Some(readable_on(header_fill));
                content.header(ui, id, payload);
            })
            .response
            .rect
            .bottom();
        if shape != NodeShape::HeaderBox {
            // A pill holds only its header.
            return;
        }

        Frame::NONE
            .inner_margin(scale_margin(style.node_padding, scale))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        for input in &inputs {
                            let row = ui.horizontal(|ui| content.input_row(ui, input));
                            input_rows.push(row.response.rect);
                        }
                    });
                    content.body(ui, id, payload);
                    ui.with_layout(Layout::top_down(Align::Max), |ui| {
                        for output in &outputs {
                            let row = ui.horizontal(|ui| content.output_row(ui, output));
                            output_rows.push(row.response.rect);
                        }
                    });
                });
            });
    });
    let scaled_rect = frame.response.rect;
    let fills = Fills {
        background_slot,
        header_slot,
        header_fill,
        rounding,
        stroke: Stroke::new(style.node_stroke.width * scale, style.node_stroke.color),
    };
    let scaled_header = paint_fills(&node_ui, style, shape, scaled_rect, header_bottom, fills);
    draw_above(&mut node_ui, content, id, payload, scaled_rect, scale);

    let to_graph = to_scaled.inverse();
    let rect = to_graph * scaled_rect;
    let rows = PinRows {
        inputs: input_rows
            .iter()
            .map(|row| (to_graph * row.center()).y)
            .collect(),
        outputs: output_rows
            .iter()
            .map(|row| (to_graph * row.center()).y)
            .collect(),
    };
    let (inputs, outputs) = pin_layouts(style, shape, rect, &rows, &inputs, &outputs);

    NodeLayout {
        rect,
        header: to_graph * scaled_header,
        header_color: header_fill,
        shape,
        inputs,
        outputs,
        chain_pins,
        culled: false,
    }
}

/// The header's padding: the style's, and for a pill as much above its
/// text as below, with room for its ends, about half its height.
fn header_margin(node_ui: &Ui, style: &CanvasStyle, shape: NodeShape, scale: f32) -> Margin {
    let mut margin = scale_margin(style.header_padding, scale);
    if shape != NodeShape::HeaderBox {
        let vertical = margin.top.max(margin.bottom);
        (margin.top, margin.bottom) = (vertical, vertical);
        let end = (node_ui.spacing().interact_size.y / 2.0)
            .round()
            .min(f32::from(i8::MAX)) as i8;
        margin.left = margin.left.saturating_add(end);
        margin.right = margin.right.saturating_add(end);
    }
    margin
}

/// What the node's fills go in and are painted with.
struct Fills {
    background_slot: egui::layers::ShapeIdx,
    header_slot: egui::layers::ShapeIdx,
    header_fill: egui::Color32,
    rounding: CornerRadius,
    stroke: Stroke,
}

/// The node's fills, now that its size is known: a pill filled whole with
/// the header's colour, a header box's body and its header across its
/// width. Returns the header's rect, a pill's whole one.
fn paint_fills(
    node_ui: &Ui,
    style: &CanvasStyle,
    shape: NodeShape,
    scaled_rect: Rect,
    header_bottom: f32,
    fills: Fills,
) -> Rect {
    if let Some(outline) = shape.outline(scaled_rect) {
        node_ui.painter().set(
            fills.background_slot,
            Shape::convex_polygon(outline, fills.header_fill, fills.stroke),
        );
        return scaled_rect;
    }
    node_ui.painter().set(
        fills.background_slot,
        Shape::Rect(RectShape::new(
            scaled_rect,
            fills.rounding,
            style.node_fill,
            fills.stroke,
            StrokeKind::Middle,
        )),
    );
    let scaled_header = Rect::from_min_max(scaled_rect.min, pos2(scaled_rect.max.x, header_bottom));
    node_ui.painter().set(
        fills.header_slot,
        Shape::rect_filled(
            scaled_header,
            CornerRadius {
                nw: fills.rounding.nw,
                ne: fills.rounding.ne,
                sw: 0,
                se: 0,
            },
            fills.header_fill,
        ),
    );
    scaled_header
}

/// Black or white, whichever stands out more on `fill`: the higher WCAG
/// contrast ratio, black's being `(L + 0.05) / 0.05` and white's
/// `1.05 / (L + 0.05)` for its relative luminance `L`.
fn readable_on(fill: egui::Color32) -> egui::Color32 {
    let linear = egui::Rgba::from(fill).to_opaque();
    let luminance = 0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b();
    let on_black = (luminance + 0.05) / 0.05;
    let on_white = 1.05 / (luminance + 0.05);
    if on_black >= on_white {
        egui::Color32::BLACK
    } else {
        egui::Color32::WHITE
    }
}

/// Graph space: the height of each pin's row, by side.
struct PinRows {
    inputs: Vec<f32>,
    outputs: Vec<f32>,
}

/// Where each pin goes: down a header box's sides by its row, at the middle
/// of a pill's ends - its tip, if pointed.
fn pin_layouts(
    style: &CanvasStyle,
    shape: NodeShape,
    rect: Rect,
    rows: &PinRows,
    inputs: &[super::InputSpec],
    outputs: &[super::OutputSpec],
) -> (Vec<InputPinLayout>, Vec<OutputPinLayout>) {
    let pin_size = Vec2::splat(style.pin_size);
    let heights = |rows: &[f32], count: usize| -> Vec<f32> {
        match shape {
            NodeShape::HeaderBox => rows.to_vec(),
            NodeShape::Pill | NodeShape::PointedPill { .. } => vec![rect.center().y; count],
        }
    };
    let inputs = (inputs.iter())
        .zip(heights(&rows.inputs, inputs.len()))
        .map(|(input, y)| InputPinLayout {
            id: input.id,
            rect: Rect::from_center_size(pos2(rect.left(), y), pin_size),
            look: input.look,
            policy: input.policy,
        })
        .collect();
    let outputs = (outputs.iter())
        .zip(heights(&rows.outputs, outputs.len()))
        .map(|(output, y)| OutputPinLayout {
            id: output.id,
            rect: Rect::from_center_size(pos2(rect.right(), y), pin_size),
            look: output.look,
        })
        .collect();
    (inputs, outputs)
}

/// What marks one node out from the rest.
pub(super) struct NodeMarks<I> {
    /// The outline around it: selected, or about to be cut.
    pub outline: Option<egui::Color32>,
    /// The pin the pointer is on, wherever it is - only this node's own is
    /// drawn.
    pub hovered_pin: Option<AnyPin<I>>,
}

/// Paints one node's outline and its pins, in the same pass as the node so
/// that a node drawn later covers them - they belong to it, not to the canvas.
/// The outline goes under the pins, so a selected node's pins stay whole. Why
/// not on the overlay: `199-Crisp Text.md`.
///
/// `layout` is in graph units; `scale` puts it in the units the nodes layer is
/// drawn in.
pub(super) fn draw_marks<I: NodeIdentifier>(
    painter: &egui::Painter,
    style: &CanvasStyle,
    scale: f32,
    id: I,
    layout: &NodeLayout,
    marks: &NodeMarks<I>,
) {
    let to_scaled = TSTransform::from_scaling(scale);
    if let Some(color) = marks.outline {
        // On the node's own outline with the stroke centred on its edge: the
        // inner half covers the node's anti-aliased edge pixels, the outer
        // half is the visible halo, and there is no second shape to leave a
        // gap at the rounded corners.
        let stroke = Stroke::new(style.selection_width * scale, color);
        match layout.shape.outline(to_scaled * layout.rect) {
            Some(outline) => {
                painter.add(Shape::closed_line(outline, stroke));
            }
            None => {
                painter.rect_stroke(
                    to_scaled * layout.rect,
                    scaled_corner_radius(style, scale),
                    stroke,
                    StrokeKind::Middle,
                );
            }
        }
    }
    let pin_stroke = Stroke::new(style.pin_stroke.width * scale, style.pin_stroke.color);
    for (pin, rect) in layout.pins(id) {
        let Some(look) = layout.pin_look(pin) else {
            continue;
        };
        let (rect, look) = if marks.hovered_pin == Some(pin) {
            let color = highlight(look.color);
            (
                rect.expand(style.pin_size * 0.35),
                PinLook { color, ..look },
            )
        } else {
            (rect, look)
        };
        draw_pin(painter, look, to_scaled * rect, pin_stroke);
    }
}

/// What the content draws above the node (`NodeContent::above`), centred
/// on it and just clear of its top, in a child that takes no room of the
/// node's.
fn draw_above<C: NodeContent>(
    node_ui: &mut Ui,
    content: &mut C,
    id: C::Id,
    payload: &C::Node,
    scaled_rect: Rect,
    scale: f32,
) {
    const GAP: f32 = 2.0;
    const ROOM: f32 = 40.0;
    let room = Rect::from_min_max(
        pos2(
            scaled_rect.left() - scaled_rect.width(),
            scaled_rect.top() - ROOM * scale,
        ),
        pos2(
            scaled_rect.right() + scaled_rect.width(),
            scaled_rect.top() - GAP * scale,
        ),
    );
    let mut above = node_ui.new_child(
        UiBuilder::new()
            .id_salt("above")
            .max_rect(room)
            .layout(Layout::bottom_up(Align::Center)),
    );
    content.above(&mut above, id, payload);
}

/// How many dots fit in a pin.
pub const MAX_PIN_DOTS: u8 = 4;

pub(super) fn draw_pin(painter: &egui::Painter, look: PinLook, rect: Rect, stroke: Stroke) {
    let PinLook {
        color: fill,
        dots,
        shape,
    } = look;
    match shape {
        PinShape::Circle => painter.circle(rect.center(), rect.width() / 2.0, fill, stroke),
        PinShape::Square => painter.rect(rect, 0.0, fill, stroke, StrokeKind::Middle),
        PinShape::Diamond => {
            let center = rect.center();
            let (half_width, half_height) = (rect.width() / 2.0, rect.height() / 2.0);
            let corners = vec![
                center - egui::vec2(0.0, half_height),
                center + egui::vec2(half_width, 0.0),
                center + egui::vec2(0.0, half_height),
                center - egui::vec2(half_width, 0.0),
            ];
            painter.add(egui::Shape::convex_polygon(corners, fill, stroke))
        }
        PinShape::Arrow => {
            let corners = vec![
                rect.left_top(),
                rect.right_center(),
                rect.left_bottom(),
            ];
            painter.add(egui::Shape::convex_polygon(corners, fill, stroke))
        }
        PinShape::Stack => {
            // The card behind, up and to the right, outlined in the fill.
            let offset = rect.width() * 0.3;
            let behind = rect
                .translate(egui::vec2(offset, -offset))
                .shrink(offset * 0.5);
            painter.rect_stroke(
                behind,
                0.0,
                Stroke::new(offset * 0.5, fill),
                StrokeKind::Middle,
            );
            painter.rect(
                rect.shrink(offset * 0.5),
                0.0,
                fill,
                stroke,
                StrokeKind::Middle,
            )
        }
    };
    // An arrow is narrower towards its tip: its dots sit closer, towards its wide end.
    let (center_x, spacing) = match shape {
        PinShape::Arrow => (rect.left() + rect.width() * 0.4, 0.75),
        PinShape::Circle | PinShape::Square | PinShape::Diamond | PinShape::Stack => {
            (rect.center().x, 1.0)
        }
    };
    draw_dots(painter, rect, center_x, spacing, fill, dots);
}

/// `dots` small dots in a row across the middle of `rect`, centred on `center_x` and `spacing`
/// times their usual distance apart, dark on a light fill and light on a dark one, at most
/// [`MAX_PIN_DOTS`].
fn draw_dots(
    painter: &egui::Painter,
    rect: Rect,
    center_x: f32,
    spacing: f32,
    fill: egui::Color32,
    dots: u8,
) {
    let dots = dots.min(MAX_PIN_DOTS);
    if dots == 0 {
        return;
    }
    // Judged on the colour as drawn opaque: a translucent pin's premultiplied
    // channels would always read dark.
    let opaque = egui::Rgba::from(fill).to_opaque();
    let is_light = egui::Color32::from(opaque).intensity() > 0.5;
    let ink = if is_light {
        egui::Color32::from_black_alpha(200)
    } else {
        egui::Color32::from_white_alpha(220)
    };
    let radius = rect.width() * 0.1;
    let step = rect.width() * 0.28 * spacing;
    let first = center_x - step * f32::from(dots - 1) / 2.0;
    for index in 0..dots {
        let center = egui::pos2(first + step * f32::from(index), rect.center().y);
        painter.circle_filled(center, radius, ink);
    }
}

/// A lighter shade of a colour, for what the pointer is on.
pub(super) fn highlight(color: egui::Color32) -> egui::Color32 {
    color.lerp_to_gamma(egui::Color32::WHITE, 0.35)
}

/// Where one node goes this frame.
pub(super) struct NodePlacement<I> {
    pub id: I,
    /// Graph space, the node's top-left corner.
    pub pos: egui::Pos2,
    /// What the node measured last time. The frame it first appears it is
    /// laid out against `style.default_node_size` instead, as egui's own
    /// `Area` does.
    pub known_size: Option<Vec2>,
}

/// The factor between graph units and the units the `Ui` handed to
/// `NodeContent` is laid out in - the zoom, when zoomed in past 1, so that
/// text is rasterised at the size it is shown at. Multiply a hard-coded
/// graph-space size by it before handing it to a widget. See
/// `199-Crisp Text.md`.
pub fn content_scale(ui: &Ui) -> f32 {
    ui.ctx()
        .data(|data| data.get_temp(content_scale_key(ui.layer_id())))
        .unwrap_or(1.0)
}

/// The `content_scale` at `zoom`: zooming out shrinks content as it is
/// drawn, rasterised at its size; only zooming in needs it laid out bigger.
pub(super) fn content_scale_at_zoom(zoom: f32) -> f32 {
    zoom.max(1.0)
}

pub(super) fn content_scale_key(layer: egui::LayerId) -> Id {
    layer.id.with("egui_noodle_content_scale")
}

pub(super) fn scaled_corner_radius(style: &CanvasStyle, scale: f32) -> CornerRadius {
    CornerRadius::same((style.node_rounding * scale).round() as u8)
}

fn scale_margin(margin: Margin, scale: f32) -> Margin {
    #[expect(
        clippy::disallowed_methods,
        reason = "constant bounds in order, which never panic: this crate depends on no workspace crate, so not on `utils::Clamped`"
    )]
    let scaled = |side: i8| (side as f32 * scale).round().clamp(0.0, i8::MAX as f32) as i8;
    Margin {
        left: scaled(margin.left),
        right: scaled(margin.right),
        top: scaled(margin.top),
        bottom: scaled(margin.bottom),
    }
}

/// Scales every length in the style that node content lays out with. egui
/// offers nothing for this itself; what is covered is what ordinary widgets
/// read.
fn scale_style(style: &mut Style, scale: f32) {
    if scale == 1.0 {
        return;
    }
    for font in style.text_styles.values_mut() {
        font.size *= scale;
    }
    let spacing = &mut style.spacing;
    spacing.item_spacing *= scale;
    spacing.button_padding *= scale;
    spacing.menu_margin = scale_margin(spacing.menu_margin, scale);
    spacing.window_margin = scale_margin(spacing.window_margin, scale);
    spacing.indent *= scale;
    spacing.interact_size *= scale;
    spacing.slider_width *= scale;
    spacing.slider_rail_height *= scale;
    spacing.combo_width *= scale;
    spacing.text_edit_width *= scale;
    spacing.icon_width *= scale;
    spacing.icon_width_inner *= scale;
    spacing.icon_spacing *= scale;
    spacing.combo_height *= scale;
    let widgets = &mut style.visuals.widgets;
    for visuals in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        visuals.bg_stroke.width *= scale;
        visuals.fg_stroke.width *= scale;
        visuals.expansion *= scale;
        visuals.corner_radius = scale_corner_radius(visuals.corner_radius, scale);
    }
    style.visuals.selection.stroke.width *= scale;
}

fn scale_corner_radius(radius: CornerRadius, scale: f32) -> CornerRadius {
    let scaled = |corner: u8| (corner as f32 * scale).round().min(u8::MAX as f32) as u8;
    CornerRadius {
        nw: scaled(radius.nw),
        ne: scaled(radius.ne),
        sw: scaled(radius.sw),
        se: scaled(radius.se),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_s_text_is_black_on_a_light_fill_and_white_on_a_dark_one() {
        let amber = egui::Color32::from_rgb(0xff, 0xbd, 0x24);
        assert_eq!(readable_on(amber), egui::Color32::BLACK);
        let navy = egui::Color32::from_rgb(0x20, 0x20, 0x60);
        assert_eq!(readable_on(navy), egui::Color32::WHITE);
    }
}
