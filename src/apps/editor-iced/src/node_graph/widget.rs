use super::*;
use iced::advanced::layout;
use iced::advanced::renderer;
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::clipboard;
use iced::advanced::{Layout, Shell, Widget};
use iced::event::Event;
use iced::mouse;
use iced::widget::canvas;
use iced::{Element, Length, Point, Rectangle, Size, Transformation, Vector};

/// Custom widget that renders a node graph with pan/zoom.
/// - Background layer: canvas for grid + connection wires
/// - Foreground layer: real iced widgets for each node, positioned via render-time transform
pub struct NodeGraphWidget<'a> {
    graph: &'a NodeGraph,
    node_elements: Vec<Element<'a, Message>>,
}

impl<'a> NodeGraphWidget<'a> {
    pub fn new(graph: &'a NodeGraph) -> Self {
        let node_elements = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| build_node_widget(index, node))
            .collect();
        Self {
            graph,
            node_elements,
        }
    }
}

/// Build a real iced widget for a single node.
fn build_node_widget(index: usize, node: &Node) -> Element<'_, Message> {
    use iced::widget::{button, column, container, row, text};
    use iced::{Background, Border, Color, Theme};

    let header = container(text(node.name.clone()).size(11).color(Color::WHITE))
        .width(NODE_WIDTH)
        .padding(4)
        .center_x(Length::Fill)
        .style(move |_theme: &Theme| iced::widget::container::Style {
            background: Some(Background::Color(node.color)),
            ..Default::default()
        });

    let mut pin_rows: Vec<Element<'_, Message>> = Vec::new();
    let pin_count = node.inputs.len().max(node.outputs.len());
    for i in 0..pin_count {
        let input_label: Element<'_, Message> = if let Some(label) = node.inputs.get(i) {
            row![
                container("")
                    .width(PIN_RADIUS * 2.0)
                    .height(PIN_RADIUS * 2.0)
                    .style(|_theme: &Theme| iced::widget::container::Style {
                        background: Some(Background::Color(Color::from_rgb(0.5, 0.7, 0.9))),
                        border: Border {
                            radius: PIN_RADIUS.into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                text(label.clone()).size(10).color(Color::from_rgb(0.7, 0.7, 0.7)),
            ]
            .spacing(3)
            .align_y(iced::Alignment::Center)
            .into()
        } else {
            text("").into()
        };

        let output_label: Element<'_, Message> = if let Some(label) = node.outputs.get(i) {
            row![
                text(label.clone()).size(10).color(Color::from_rgb(0.7, 0.7, 0.7)),
                container("")
                    .width(PIN_RADIUS * 2.0)
                    .height(PIN_RADIUS * 2.0)
                    .style(|_theme: &Theme| iced::widget::container::Style {
                        background: Some(Background::Color(Color::from_rgb(0.9, 0.6, 0.4))),
                        border: Border {
                            radius: PIN_RADIUS.into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
            ]
            .spacing(3)
            .align_y(iced::Alignment::Center)
            .into()
        } else {
            text("").into()
        };

        pin_rows.push(
            row![
                container(input_label).width(Length::Fill),
                container(output_label).width(Length::Shrink),
            ]
            .width(Length::Fill)
            .into(),
        );
    }

    let body = column(pin_rows).spacing(2).padding(4).width(NODE_WIDTH);

    let add_button = button(text("+").size(12))
        .on_press(Message::NodeCreated {
            position: Point::new(node.position.x + NODE_WIDTH + 50.0, node.position.y),
        })
        .padding(2);

    let node_widget = container(
        column![header, body, add_button]
            .width(NODE_WIDTH)
            .spacing(0),
    )
    .style(|_theme: &Theme| iced::widget::container::Style {
        background: Some(Background::Color(Color::from_rgb(0.2, 0.2, 0.22))),
        border: Border {
            color: Color::from_rgb(0.35, 0.35, 0.38),
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    });

    node_widget.into()
}

/// State for the node graph widget — tracks interaction (dragging, panning).
pub struct NodeGraphState {
    interaction: Interaction,
    children_state: Vec<Tree>,
    wire_cache: canvas::Cache,
}

#[derive(Default)]
enum Interaction {
    #[default]
    None,
    DraggingNode {
        index: usize,
        offset: Vector,
    },
    Panning {
        start: Point,
        original_translation: Vector,
    },
}

impl Default for NodeGraphState {
    fn default() -> Self {
        Self {
            interaction: Interaction::None,
            children_state: Vec::new(),
            wire_cache: canvas::Cache::default(),
        }
    }
}

/// Transformation from world space to screen space (relative to widget origin).
fn graph_transformation(graph: &NodeGraph, bounds_size: Size) -> Transformation {
    let center = Vector::new(bounds_size.width / 2.0, bounds_size.height / 2.0);
    Transformation::translate(
        center.x + graph.translation.x * graph.scaling,
        center.y + graph.translation.y * graph.scaling,
    ) * Transformation::scale(graph.scaling)
}

fn screen_to_world(pos: Point, graph: &NodeGraph, bounds_size: Size) -> Point {
    let center = Vector::new(bounds_size.width / 2.0, bounds_size.height / 2.0);
    Point::new(
        (pos.x - center.x) / graph.scaling - graph.translation.x,
        (pos.y - center.y) / graph.scaling - graph.translation.y,
    )
}

fn visible_rect(graph: &NodeGraph, bounds_size: Size) -> Rectangle {
    let width = bounds_size.width / graph.scaling;
    let height = bounds_size.height / graph.scaling;
    Rectangle::new(
        Point::new(
            -graph.translation.x - width / 2.0,
            -graph.translation.y - height / 2.0,
        ),
        Size::new(width, height),
    )
}

fn rectangles_overlap(a: &Rectangle, b: &Rectangle) -> bool {
    a.x < b.x + b.width && a.x + a.width > b.x && a.y < b.y + b.height && a.y + a.height > b.y
}

impl<'a> Widget<Message, iced::Theme, iced::Renderer> for NodeGraphWidget<'a> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<NodeGraphState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(NodeGraphState::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.node_elements.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.node_elements);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();

        // Layout each node widget at origin — actual positioning is done
        // at draw/event time via with_transformation + with_translation.
        let children: Vec<layout::Node> = self
            .node_elements
            .iter_mut()
            .zip(tree.children.iter_mut())
            .map(|(element, child_tree)| {
                let child_limits =
                    layout::Limits::new(Size::ZERO, Size::new(NODE_WIDTH, f32::INFINITY));
                element
                    .as_widget_mut()
                    .layout(child_tree, renderer, &child_limits)
            })
            .collect();

        layout::Node::with_children(size, children)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<NodeGraphState>();
        let transformation = graph_transformation(self.graph, bounds.size());
        let inverse = transformation.inverse();

        // First, let node widgets handle events (buttons, etc.)
        // Each node's widget is laid out at origin, so we transform the cursor
        // into that node's local space: inverse(graph_transform * node_translate).
        let visible = visible_rect(self.graph, bounds.size());
        for (i, (element, child_tree)) in self
            .node_elements
            .iter_mut()
            .zip(tree.children.iter_mut())
            .enumerate()
        {
            let node = &self.graph.nodes[i];
            let node_bounds = Rectangle::new(node.position, node.size());
            if !rectangles_overlap(&node_bounds, &visible) {
                continue;
            }
            let node_transform = transformation
                * Transformation::translate(node.position.x, node.position.y);
            let node_cursor = cursor * node_transform.inverse();
            let child_layout = layout.children().nth(i).unwrap();
            element.as_widget_mut().update(
                child_tree,
                event,
                child_layout,
                node_cursor,
                renderer,
                shell,
                viewport,
            );
        }

        // If a child captured the event, don't process graph-level interactions
        if shell.is_event_captured() {
            return;
        }

        // Graph-level interactions: pan, zoom, node drag
        let Some(cursor_pos) = cursor.position_in(bounds) else {
            // Handle releases outside bounds
            if let Event::Mouse(
                mouse::Event::ButtonReleased(_),
            ) = event
            {
                state.interaction = Interaction::None;
            }
            return;
        };
        let world_pos = screen_to_world(cursor_pos, self.graph, bounds.size());

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                // Check if clicking on a node body (for dragging)
                for (i, node) in self.graph.nodes.iter().enumerate().rev() {
                    let node_bounds = Rectangle::new(node.position, node.size());
                    if node_bounds.contains(world_pos) {
                        state.interaction = Interaction::DraggingNode {
                            index: i,
                            offset: Vector::new(
                                node.position.x - world_pos.x,
                                node.position.y - world_pos.y,
                            ),
                        };
                        shell.capture_event();
                        return;
                    }
                }
            }

            Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Right | mouse::Button::Middle,
            )) => {
                state.interaction = Interaction::Panning {
                    start: cursor_pos,
                    original_translation: self.graph.translation,
                };
                shell.capture_event();
            }

            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                match &state.interaction {
                    Interaction::DraggingNode { index, offset } => {
                        let new_pos =
                            Point::new(world_pos.x + offset.x, world_pos.y + offset.y);
                        shell.publish(Message::NodeMoved {
                            index: *index,
                            position: new_pos,
                        });
                        shell.capture_event();
                    }
                    Interaction::Panning {
                        start,
                        original_translation,
                    } => {
                        let delta = cursor_pos - *start;
                        let new_translation = *original_translation
                            + Vector::new(delta.x / self.graph.scaling, delta.y / self.graph.scaling);
                        shell.publish(Message::Translated(new_translation));
                        shell.capture_event();
                    }
                    Interaction::None => {}
                }
            }

            Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left | mouse::Button::Right | mouse::Button::Middle,
            )) => {
                if !matches!(state.interaction, Interaction::None) {
                    state.interaction = Interaction::None;
                    shell.capture_event();
                }
            }

            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let scroll_y = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y / 30.0,
                };

                let old_scaling = self.graph.scaling;
                let new_scaling =
                    (self.graph.scaling * (1.0 + scroll_y / 10.0)).clamp(MIN_SCALING, MAX_SCALING);

                let cursor_to_center =
                    cursor_pos - Point::new(bounds.width / 2.0, bounds.height / 2.0);
                let factor = new_scaling - old_scaling;
                let new_translation = self.graph.translation
                    - Vector::new(
                        cursor_to_center.x * factor / (old_scaling * old_scaling),
                        cursor_to_center.y * factor / (old_scaling * old_scaling),
                    );

                shell.publish(Message::Scaled(new_scaling, new_translation));
                shell.capture_event();
            }

            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;

        let bounds = layout.bounds();
        let transformation = graph_transformation(self.graph, bounds.size());

        // Clip everything to the widget bounds
        renderer.with_layer(bounds, |renderer| {
            // Background
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    ..Default::default()
                },
                iced::Background::Color(iced::Color::from_rgb(0.12, 0.12, 0.12)),
            );

            // Wires (drawn in world space, transformed to screen)
            renderer.with_transformation(transformation, |renderer| {
                draw_wires(renderer, self.graph, bounds.size());
            });

            // Node widgets: each drawn with graph transform + per-node offset
            let visible = visible_rect(self.graph, bounds.size());
            for (i, (element, child_tree)) in self
                .node_elements
                .iter()
                .zip(tree.children.iter())
                .enumerate()
            {
                let node = &self.graph.nodes[i];
                let node_bounds = Rectangle::new(node.position, node.size());
                if !rectangles_overlap(&node_bounds, &visible) {
                    continue;
                }
                let child_layout = layout.children().nth(i).unwrap();
                let node_transform = transformation
                    * Transformation::translate(node.position.x, node.position.y);
                renderer.with_transformation(node_transform, |renderer| {
                    element.as_widget().draw(
                        child_tree,
                        renderer,
                        theme,
                        style,
                        child_layout,
                        cursor,
                        viewport,
                    );
                });
            }
        });
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<NodeGraphState>();
        match &state.interaction {
            Interaction::DraggingNode { .. } => mouse::Interaction::Grabbing,
            Interaction::Panning { .. } => mouse::Interaction::Grabbing,
            Interaction::None => {
                let bounds = layout.bounds();
                if let Some(cursor_pos) = cursor.position_in(bounds) {
                    let world_pos = screen_to_world(cursor_pos, self.graph, bounds.size());
                    for node in self.graph.nodes.iter().rev() {
                        let node_bounds = Rectangle::new(node.position, node.size());
                        if node_bounds.contains(world_pos) {
                            return mouse::Interaction::Grab;
                        }
                    }
                }
                mouse::Interaction::default()
            }
        }
    }
}

/// Draw connection wires. This uses the renderer's quad/path drawing.
/// For simplicity we draw simple straight lines; bezier curves would need canvas.
fn draw_wires(renderer: &mut iced::Renderer, graph: &NodeGraph, _bounds_size: Size) {
    use iced::advanced::Renderer as _;

    for connection in &graph.connections {
        let from = graph.nodes[connection.from_node].output_pin_position(connection.from_pin);
        let to = graph.nodes[connection.to_node].input_pin_position(connection.to_pin);

        // Draw wire as a thin quad (iced renderer doesn't have line primitives,
        // so we approximate with a 2px tall quad)
        let mid_x = (from.x + to.x) / 2.0;
        let wire_thickness = 2.0;

        // Horizontal segment from output
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle::new(
                    Point::new(from.x, from.y - wire_thickness / 2.0),
                    Size::new(mid_x - from.x, wire_thickness),
                ),
                ..Default::default()
            },
            iced::Background::Color(iced::Color::from_rgb(0.5, 0.5, 0.5)),
        );

        // Vertical segment
        let (top_y, height) = if from.y < to.y {
            (from.y, to.y - from.y)
        } else {
            (to.y, from.y - to.y)
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle::new(
                    Point::new(mid_x - wire_thickness / 2.0, top_y),
                    Size::new(wire_thickness, height),
                ),
                ..Default::default()
            },
            iced::Background::Color(iced::Color::from_rgb(0.5, 0.5, 0.5)),
        );

        // Horizontal segment to input
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle::new(
                    Point::new(mid_x, to.y - wire_thickness / 2.0),
                    Size::new(to.x - mid_x, wire_thickness),
                ),
                ..Default::default()
            },
            iced::Background::Color(iced::Color::from_rgb(0.5, 0.5, 0.5)),
        );
    }
}

impl<'a> From<NodeGraphWidget<'a>> for Element<'a, Message> {
    fn from(widget: NodeGraphWidget<'a>) -> Self {
        Self::new(widget)
    }
}
