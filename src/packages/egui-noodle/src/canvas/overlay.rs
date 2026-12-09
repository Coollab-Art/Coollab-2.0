//! What is painted over every node: the box-selection rectangle, snap guides,
//! the `+` on a hovered wire, the wire being dragged, and the cutting stroke.
//! What belongs to one node - its selection outline and its pins - is painted
//! with that node instead (`node_ui::draw_marks`), so a node in front covers
//! it; and a wire's highlight is painted with the wires, behind the nodes, as
//! `wire_highlight` says.

use super::{
    CanvasStyle, GraphLayout, NodeLayout, Selection, SelectionColor, WireEndpoints,
    gestures::{Gesture, Hovered, InsertTarget},
    node_ui::{self, highlight},
    round_corners, route_wire, screen_stroke,
};
use crate::{AnyPin, NodeIdentifier, PinLook};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};

pub(super) struct OverlayInput<'a, I> {
    pub layout: &'a GraphLayout<I>,
    pub gesture: &'a Gesture<I>,
    /// The `+` on the hovered wire, and whether the pointer is on it.
    pub insert_button: Option<(Rect, bool)>,
    pub zoom: f32,
}

pub(super) fn draw_overlay<I: NodeIdentifier>(
    painter: &Painter,
    input: OverlayInput<'_, I>,
    style: &CanvasStyle,
) {
    let OverlayInput {
        layout,
        gesture,
        insert_button,
        zoom,
    } = input;

    if let Some((rect, pointer_on_it)) = insert_button {
        draw_insert_button(painter, rect, pointer_on_it, style, zoom);
    }

    match gesture {
        Gesture::Idle => {}
        Gesture::BoxSelecting { start, current, .. } => {
            let rect = Rect::from_two_pos(*start, *current);
            painter.rect_filled(rect, 0.0, style.box_select_fill);
            painter.rect_stroke(
                rect,
                0.0,
                screen_stroke(style.box_select_stroke, zoom),
                StrokeKind::Middle,
            );
        }
        Gesture::DraggingNodes {
            guide_x, guide_y, ..
        } => {
            let stroke = screen_stroke(style.snap_guide_stroke, zoom);
            if let Some(guide) = guide_x {
                painter.line_segment(
                    [
                        pos2(guide.at, guide.span.min),
                        pos2(guide.at, guide.span.max),
                    ],
                    stroke,
                );
            }
            if let Some(guide) = guide_y {
                painter.line_segment(
                    [
                        pos2(guide.span.min, guide.at),
                        pos2(guide.span.max, guide.at),
                    ],
                    stroke,
                );
            }
        }
        Gesture::Cutting { stroke, .. } => {
            if stroke.len() >= 2 {
                painter.add(Shape::line(
                    stroke.clone(),
                    screen_stroke(style.wire_cut_stroke, zoom),
                ));
            }
        }
        Gesture::DraggingWire {
            origin,
            current,
            drop_targets,
        } => {
            let color = (layout.pin_look(*origin)).map_or(Color32::GRAY, |look| look.color);
            // Every pin it can land on, marked lightly.
            for target in drop_targets {
                draw_pin_highlight(painter, layout, *target, style.drop_target_growth, style);
            }
            // Over a pin it can land on, the preview is the wire as it will
            // be; elsewhere its loose end is the pointer.
            let target = layout
                .pin_at(*current, style.pin_hit_expansion)
                .filter(|target| drop_targets.contains(target));
            if let Some(ends) = drag_ends(layout, *origin, target, *current) {
                let route = route_wire(&ends, &style.wire_routing, 0.0);
                painter.add(Shape::line(
                    round_corners(
                        &route,
                        style.wire_routing.corner_radius,
                        style.wire_tolerance / zoom,
                    ),
                    Stroke::new(style.wire_width, color),
                ));
            }
            if let Some(target) = target {
                draw_pin_highlight(painter, layout, target, style.landing_growth, style);
            }
        }
    }
}

/// The outline colour for a node that is selected or about to be cut.
pub(super) fn node_outline<I: NodeIdentifier>(
    id: I,
    node: &NodeLayout,
    selection: &Selection<I>,
    gesture: &Gesture<I>,
    style: &CanvasStyle,
) -> Option<Color32> {
    if gesture.cut_nodes().contains(&id) {
        return Some(style.wire_cut_stroke.color);
    }
    selection
        .contains_node(id)
        .then_some(match style.selection_color {
            SelectionColor::Fixed(color) => color,
            SelectionColor::Own => node.header_color,
        })
}

/// How a wire is marked out from the others: a selected wire is outlined
/// whatever else marks it.
#[derive(Clone, Copy, Default)]
pub(super) struct WireHighlight {
    /// A wider stroke *behind* the wire, so its own colour still reads down
    /// the middle. What a selected wire gets, to match a selected node's halo.
    pub outline: Option<Color32>,
    /// A wider stroke *over* the wire, replacing its colour, narrower than
    /// the outline so the outline still shows either side.
    pub restroke: Option<Color32>,
}

/// How to mark a wire out: the cut colour over a wire about to be cut or one
/// a dragged node cannot go into, a lighter shade of its own over the hovered
/// wire or the one a dragged node would be inserted into, and the selection
/// colour as an outline behind a selected wire.
pub(super) fn wire_highlight<I: NodeIdentifier>(
    drawn: &super::WireLayout<I>,
    selection: &Selection<I>,
    gesture: &Gesture<I>,
    hovered: Hovered<I>,
    style: &CanvasStyle,
) -> WireHighlight {
    let wire = drawn.wire;
    let outline = selection
        .contains_wire(wire)
        .then_some(match style.selection_color {
            SelectionColor::Fixed(color) => color,
            SelectionColor::Own => highlight(drawn.color),
        });
    let restroke = match gesture {
        Gesture::Cutting { wires, .. } if wires.contains(&wire) => {
            Some(style.wire_cut_stroke.color)
        }
        Gesture::DraggingNodes {
            insert_target: Some(InsertTarget { wire: target, pins }),
            ..
        } if *target == wire => Some(if pins.is_some() {
            highlight(drawn.color)
        } else {
            style.wire_cut_stroke.color
        }),
        _ => (hovered.wire == Some(wire)).then(|| highlight(drawn.color)),
    };
    // Lighter still where it would merge into the outline.
    let restroke = restroke.map(|color| {
        if Some(color) == outline {
            highlight(color)
        } else {
            color
        }
    });
    WireHighlight { outline, restroke }
}

/// The wire being dragged from `origin`, ready to route: between two drawn
/// pins when it is over `target`, to a loose end at the pointer otherwise.
fn drag_ends<I: NodeIdentifier>(
    layout: &GraphLayout<I>,
    origin: AnyPin<I>,
    target: Option<AnyPin<I>>,
    pointer: Pos2,
) -> Option<WireEndpoints> {
    match (origin, target) {
        (AnyPin::Out(from), Some(AnyPin::In(to))) | (AnyPin::In(to), Some(AnyPin::Out(from))) => {
            Some(WireEndpoints {
                from: layout.output(from)?.rect.center(),
                to: layout.input(to)?.rect.center(),
                from_node: layout.nodes.get(&from.node)?.rect,
                to_node: layout.nodes.get(&to.node)?.rect,
            })
        }
        (AnyPin::Out(from), _) => Some(WireEndpoints {
            from: layout.output(from)?.rect.center(),
            to: pointer,
            from_node: layout.nodes.get(&from.node)?.rect,
            to_node: Rect::from_pos(pointer),
        }),
        (AnyPin::In(to), _) => Some(WireEndpoints {
            from: pointer,
            to: layout.input(to)?.rect.center(),
            from_node: Rect::from_pos(pointer),
            to_node: layout.nodes.get(&to.node)?.rect,
        }),
    }
}

fn draw_insert_button(
    painter: &Painter,
    rect: Rect,
    pointer_on_it: bool,
    style: &CanvasStyle,
    zoom: f32,
) {
    let fill = if pointer_on_it {
        highlight(style.insert_button_fill)
    } else {
        style.insert_button_fill
    };
    painter.circle_filled(rect.center(), rect.width() / 2.0, fill);
    let arm = rect.width() * 0.28;
    let stroke = Stroke::new((rect.width() * 0.12).max(1.0 / zoom), Color32::WHITE);
    painter.line_segment(
        [
            rect.center() - vec2(arm, 0.0),
            rect.center() + vec2(arm, 0.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            rect.center() - vec2(0.0, arm),
            rect.center() + vec2(0.0, arm),
        ],
        stroke,
    );
}

/// A pin a dragged wire may land on, grown by `growth` of its size. Over
/// every node, unlike a node's own pins: it is feedback for the drag, not
/// part of the node.
fn draw_pin_highlight<I: NodeIdentifier>(
    painter: &Painter,
    layout: &GraphLayout<I>,
    pin: AnyPin<I>,
    growth: f32,
    style: &CanvasStyle,
) {
    if let (Some(rect), Some(look)) = (layout.pin_rect(pin), layout.pin_look(pin)) {
        let color = highlight(look.color);
        node_ui::draw_pin(
            painter,
            PinLook { color, ..look },
            rect.expand(style.pin_size * growth),
            style.pin_stroke,
        );
    }
}
