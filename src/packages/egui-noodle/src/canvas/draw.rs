//! Building and painting one frame: every node drawn back to front, then the
//! wires routed between the pins that came out of it. What this produces is
//! the `GraphLayout` the next frame reads.

use super::{
    Canvas, CanvasStyle, NodeContent, NodeLayout, WireBadge, WireEndpoints, WireLayout, node_ui,
    overlay, round_corners, route_wire,
};
use crate::{Graph, NodeIdentifier};
use egui::{FontId, Painter, Rect, Shape, Stroke, StrokeKind, Ui, emath::TSTransform};
use std::collections::BTreeMap;

/// How far past the panel a node may sit before its content is skipped.
/// Generous, so a node half a screen away still animates in smoothly.
const CULL_MARGIN: f32 = 200.0;

impl<I: NodeIdentifier> Canvas<I> {
    /// Builds every node's content - or, for a node off-screen, places its
    /// last geometry at its position without building anything.
    pub(super) fn draw_nodes<C: NodeContent<Id = I>>(
        &self,
        nodes_ui: &mut Ui,
        graph: &Graph<C::Node, I>,
        content: &mut C,
        content_scale: f32,
        style: &CanvasStyle,
        viewport: Rect,
    ) -> BTreeMap<I, NodeLayout> {
        let cull_bounds = viewport.expand(CULL_MARGIN);
        let mut nodes = BTreeMap::new();
        for id in &self.draw_order {
            let Some(node) = graph
                .node(*id)
                .filter(|node| content.is_shown(*id, &node.payload))
            else {
                continue;
            };
            let pos = self.drawn_pos(*id, node.pos);
            let previous = self.layout.nodes.get(id);
            if let Some(previous) = previous
                && !Rect::from_min_size(pos, previous.rect.size()).intersects(cull_bounds)
            {
                nodes.insert(*id, previous.translated(pos - previous.rect.min, true));
                continue;
            }
            let drawn = node_ui::draw_node(
                nodes_ui,
                style,
                content_scale,
                content,
                &node.payload,
                node_ui::NodePlacement {
                    id: *id,
                    pos,
                    known_size: previous.map(|previous| previous.rect.size()),
                },
            );
            // With the node, not on the overlay: they are its own, so a node
            // drawn in front of it must cover them.
            node_ui::draw_marks(
                nodes_ui.painter(),
                style,
                content_scale,
                *id,
                &drawn,
                &node_ui::NodeMarks {
                    outline: overlay::node_outline(
                        *id,
                        &drawn,
                        self.shown_selection(),
                        &self.gesture,
                        style,
                    ),
                    hovered_pin: self.hovered.pin,
                },
            );
            if previous.is_none() {
                // Laid out against a placeholder size: do the frame again with
                // the real one before anyone sees it.
                nodes_ui
                    .ctx()
                    .request_discard("egui-noodle: first layout of a node");
            }
            nodes.insert(*id, drawn);
        }
        nodes
    }

    /// Routes every wire between this frame's pins, reusing last frame's
    /// polyline when neither end nor either node moved and the zoom is the
    /// same - which is nearly every wire, nearly every frame.
    pub(super) fn route_wires<C: NodeContent<Id = I>>(
        &mut self,
        graph: &Graph<C::Node, I>,
        content: &mut C,
        nodes: &BTreeMap<I, NodeLayout>,
        zoom: f32,
        painter: &Painter,
        style: &CanvasStyle,
    ) -> Vec<WireLayout<I>> {
        let same_zoom = self.layout.to_global.scaling == zoom;
        let mut previous: BTreeMap<crate::Wire<I>, WireLayout<I>> =
            std::mem::take(&mut self.layout.wires)
                .into_iter()
                .map(|wire| (wire.wire, wire))
                .collect();
        let tolerance = style.wire_tolerance / zoom;
        let content_scale = node_ui::content_scale_at_zoom(zoom);
        graph
            .wires()
            .iter()
            .filter_map(|wire| {
                let from_node = nodes.get(&wire.from.node)?;
                let to_node = nodes.get(&wire.to.node)?;
                let from_pin = from_node
                    .outputs
                    .iter()
                    .find(|pin| pin.id == wire.from.output)?;
                let to_pin = to_node.inputs.iter().find(|pin| pin.id == wire.to.input)?;
                let (from, to) = (from_pin.rect.center(), to_pin.rect.center());

                let node_unmoved = |id: I| {
                    self.layout.nodes.get(&id).map(|node| node.rect)
                        == nodes.get(&id).map(|node| node.rect)
                };
                let reusable = previous.remove(wire).filter(|last| {
                    same_zoom
                        && last.from == from
                        && last.to == to
                        && node_unmoved(wire.from.node)
                        && node_unmoved(wire.to.node)
                });
                let polyline = match reusable {
                    Some(last) => last.polyline,
                    None => round_corners(
                        &route_wire(
                            &WireEndpoints {
                                from,
                                to,
                                from_node: from_node.rect,
                                to_node: to_node.rect,
                            },
                            &style.wire_routing,
                            0.0,
                        ),
                        style.wire_routing.corner_radius,
                        tolerance,
                    ),
                };
                let mut layout = WireLayout {
                    wire: *wire,
                    from,
                    to,
                    polyline,
                    // The source pin's colour: a wire carries what the output
                    // produces, whatever the input it feeds is drawn as.
                    color: from_pin.look.color,
                    badge: None,
                };
                layout.badge = content
                    .wire_badge(wire)
                    .and_then(|text| laid_out_badge(&layout, text, content_scale, painter, style));
                Some(layout)
            })
            .collect()
    }

    pub(super) fn wire_highlights(
        &self,
        wires: &[WireLayout<I>],
        style: &CanvasStyle,
    ) -> Vec<overlay::WireHighlight> {
        wires
            .iter()
            .map(|wire| {
                overlay::wire_highlight(
                    wire,
                    self.shown_selection(),
                    &self.gesture,
                    self.hovered,
                    style,
                )
            })
            .collect()
    }
}

/// Every wire in its own colour, with the highlighted ones (selected,
/// hovered, about to be cut, about to receive a dropped node) outlined
/// behind it, restroked over it, or both. The outline stands out either side by
/// as much as a selected node's halo, so the two read as the same mark.
pub(super) fn wire_shapes<I>(
    wires: &[WireLayout<I>],
    highlights: &[overlay::WireHighlight],
    style: &CanvasStyle,
) -> Shape {
    let mut shapes = Vec::with_capacity(wires.len());
    for (wire, highlight) in wires.iter().zip(highlights) {
        if let Some(color) = highlight.outline {
            shapes.push(Shape::line(
                wire.polyline.clone(),
                Stroke::new(style.wire_width + style.selection_width, color),
            ));
        }
    }
    for wire in wires {
        shapes.push(Shape::line(
            wire.polyline.clone(),
            Stroke::new(style.wire_width, wire.color),
        ));
    }
    let wire_width = style.wire_width;
    for (wire, highlight) in wires.iter().zip(highlights) {
        if let Some(color) = highlight.restroke {
            // Narrower than an outline under it, which must still show.
            let width = match highlight.outline {
                Some(_) => (wire_width * 1.5).min(wire_width + style.selection_width / 2.0),
                None => wire_width * 1.5,
            };
            shapes.push(Shape::line(
                wire.polyline.clone(),
                Stroke::new(width, color),
            ));
        }
    }
    Shape::Vec(shapes)
}

/// Every wire's badge, in the units of the nodes' layer: graph space times
/// `content_scale`, so its text is rasterised at the size it is shown at.
pub(super) fn badge_shapes<I>(
    wires: &[WireLayout<I>],
    highlights: &[overlay::WireHighlight],
    content_scale: f32,
    style: &CanvasStyle,
) -> Shape {
    Shape::Vec(
        wires
            .iter()
            .zip(highlights)
            .filter_map(|(wire, highlight)| Some((wire, wire.badge.as_ref()?, highlight)))
            .flat_map(|(wire, badge, highlight)| {
                one_badge_shapes(badge, wire, *highlight, content_scale, style)
            })
            .collect(),
    )
}

/// `text` on `wire`, laid out, `wire_badge_offset` short of its input pin.
fn laid_out_badge<I>(
    wire: &WireLayout<I>,
    text: &str,
    content_scale: f32,
    painter: &Painter,
    style: &CanvasStyle,
) -> Option<WireBadge> {
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        FontId::proportional(style.wire_badge_text_size * content_scale),
        style.wire_badge_text_color,
    );
    let size =
        galley.size() / content_scale + style.wire_badge_padding * style.wire_badge_text_size;
    let text = text.to_owned();
    let center = wire.point_from_end(style.wire_badge_offset + size.x / 2.0)?;
    Some(WireBadge {
        text,
        rect: Rect::from_center_size(center, size),
        galley,
    })
}

/// A pill outlined in the wire's colour, or its highlight's, and its text.
fn one_badge_shapes<I>(
    badge: &WireBadge,
    wire: &WireLayout<I>,
    highlight: overlay::WireHighlight,
    content_scale: f32,
    style: &CanvasStyle,
) -> [Shape; 3] {
    let rect = TSTransform::from_scaling(content_scale) * badge.rect;
    let rounding = rect.height() / 2.0;
    let outline = highlight
        .restroke
        .or(highlight.outline)
        .unwrap_or(wire.color);
    [
        Shape::rect_filled(rect, rounding, style.wire_badge_fill),
        Shape::rect_stroke(
            rect,
            rounding,
            Stroke::new(style.wire_badge_stroke_width * content_scale, outline),
            StrokeKind::Inside,
        ),
        Shape::galley(
            rect.center() - badge.galley.size() / 2.0,
            badge.galley.clone(),
            style.wire_badge_text_color,
        ),
    ]
}

/// Multi-frame layout: what one node measures, fed back as the size it is
/// laid out against next frame. Run through a real `egui::Context`, since the
/// loop only closes through egui's own measuring.
#[cfg(test)]
mod layout_tests {
    use super::*;
    use crate::{
        ConnectionPolicy, InputId, InputSpec, OutputId, OutputSpec, PinLook, PinShape,
        SequentialNodeId,
    };
    use egui::{Color32, Vec2, pos2};

    struct TestContent;

    impl NodeContent for TestContent {
        type Node = ();
        type Id = SequentialNodeId;

        fn inputs(&mut self, _id: SequentialNodeId, _node: &()) -> Vec<InputSpec> {
            ["center_position_xy", "random_seed", "zoom_amount"]
                .iter()
                .enumerate()
                .map(|(index, label)| InputSpec {
                    id: InputId(index as u64),
                    label: (*label).to_owned(),
                    note: None,
                    look: PinLook {
                        color: Color32::RED,
                        dots: 0,
                        shape: PinShape::Circle,
                    },
                    policy: ConnectionPolicy::Single,
                })
                .collect()
        }

        fn outputs(&mut self, _id: SequentialNodeId, _node: &()) -> Vec<OutputSpec> {
            vec![OutputSpec {
                id: OutputId(0),
                label: "image".to_owned(),
                look: PinLook {
                    color: Color32::GREEN,
                    dots: 0,
                    shape: PinShape::Circle,
                },
            }]
        }

        fn title(&mut self, _id: SequentialNodeId, _node: &()) -> String {
            "cloud_eleven_with_a_long_name.fs".to_owned()
        }
    }

    /// The size one node was drawn at, over `frames` consecutive frames.
    fn node_sizes(zoom: f32, pixels_per_point: f32, frames: usize) -> Vec<Vec2> {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(pixels_per_point);
        let style = CanvasStyle::default();
        let mut canvas = Canvas::new();
        canvas.view.zoom = zoom;
        let mut graph = Graph::new();
        graph
            .add_node(SequentialNodeId(0), (), pos2(0.0, 0.0))
            .unwrap();
        (0..frames)
            .map(|_| {
                ctx.run_ui(Default::default(), |ui| {
                    canvas.show(ui, &graph, &mut TestContent, &style);
                })
                .drop_without_applying_deltas();
                canvas
                    .layout()
                    .nodes
                    .values()
                    .next()
                    .map_or(Vec2::ZERO, |node| node.rect.size())
            })
            .collect()
    }

    /// A node is laid out against the size it measured last frame, so any
    /// rounding that does not survive the round trip through `content_scale`
    /// would make it creep every frame. It has to settle instead.
    #[test]
    fn a_nodes_size_settles_and_stays_put() {
        for pixels_per_point in [1.0, 1.25, 1.5, 2.0] {
            for zoom_step in 0..=20 {
                let zoom = 0.2 + zoom_step as f32 * 0.14;
                // Four frames to settle, four more to prove it stays put.
                let sizes = node_sizes(zoom, pixels_per_point, 8);
                let (settled, last) = (sizes[4], sizes[7]);
                assert!(
                    settled == last,
                    "at {pixels_per_point} pixels per point and zoom {zoom}, a node grew from {settled:?} to {last:?}"
                );
            }
        }
    }
}
