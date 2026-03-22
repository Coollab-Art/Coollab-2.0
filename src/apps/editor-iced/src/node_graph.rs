use iced::event::Event;
use iced::mouse;
use iced::widget::canvas;
use iced::{Color, Point, Rectangle, Size, Vector};

const NODE_WIDTH: f32 = 150.0;
const NODE_HEIGHT: f32 = 60.0;
const NODE_HEADER_HEIGHT: f32 = 22.0;
const NODE_CORNER_RADIUS: f32 = 6.0;
const PIN_RADIUS: f32 = 5.0;
const MIN_SCALING: f32 = 0.2;
const MAX_SCALING: f32 = 3.0;
const GRID_SPACING: f32 = 40.0;
const AUTO_PAN_MARGIN: f32 = 40.0;
const AUTO_PAN_SPEED: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeId(usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinId {
    node: usize,
    index: usize,
    kind: PinKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinKind {
    Input,
    Output,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub position: Point,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub color: Color,
}

impl Node {
    fn height(&self) -> f32 {
        let pin_count = self.inputs.len().max(self.outputs.len()).max(1);
        NODE_HEADER_HEIGHT + pin_count as f32 * 20.0 + 8.0
    }

    fn bounds(&self) -> Rectangle {
        Rectangle::new(self.position, Size::new(NODE_WIDTH, self.height()))
    }

    fn input_pin_position(&self, index: usize) -> Point {
        Point::new(
            self.position.x,
            self.position.y + NODE_HEADER_HEIGHT + 10.0 + index as f32 * 20.0,
        )
    }

    fn output_pin_position(&self, index: usize) -> Point {
        Point::new(
            self.position.x + NODE_WIDTH,
            self.position.y + NODE_HEADER_HEIGHT + 10.0 + index as f32 * 20.0,
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Connection {
    pub from_node: usize,
    pub from_pin: usize,
    pub to_node: usize,
    pub to_pin: usize,
}

pub struct NodeGraph {
    pub nodes: Vec<Node>,
    pub connections: Vec<Connection>,
    pub translation: Vector,
    pub scaling: f32,
    cache: canvas::Cache,
}

/// The visible rectangle in world coordinates.
fn visible_rect(translation: Vector, scaling: f32, canvas_size: Size) -> Rectangle {
    let width = canvas_size.width / scaling;
    let height = canvas_size.height / scaling;
    Rectangle::new(
        Point::new(-translation.x - width / 2.0, -translation.y - height / 2.0),
        Size::new(width, height),
    )
}

fn rectangles_overlap(a: &Rectangle, b: &Rectangle) -> bool {
    a.x < b.x + b.width && a.x + a.width > b.x && a.y < b.y + b.height && a.y + a.height > b.y
}

impl Default for NodeGraph {
    fn default() -> Self {
        let node_templates = [
            (
                "UV Coordinates",
                &[][..],
                &["uv"][..],
                Color::from_rgb(0.2, 0.5, 0.8),
            ),
            (
                "Noise",
                &["position", "scale"][..],
                &["value"][..],
                Color::from_rgb(0.6, 0.3, 0.7),
            ),
            (
                "Color Mix",
                &["color A", "color B", "factor"][..],
                &["color"][..],
                Color::from_rgb(0.8, 0.4, 0.2),
            ),
            (
                "Blur",
                &["image", "radius"][..],
                &["image"][..],
                Color::from_rgb(0.4, 0.6, 0.3),
            ),
            (
                "Brightness",
                &["image", "amount"][..],
                &["image"][..],
                Color::from_rgb(0.7, 0.5, 0.2),
            ),
            (
                "Gradient",
                &["start", "end"][..],
                &["color"][..],
                Color::from_rgb(0.3, 0.4, 0.8),
            ),
            (
                "Transform",
                &["image", "offset", "scale"][..],
                &["image"][..],
                Color::from_rgb(0.5, 0.3, 0.6),
            ),
            (
                "Output",
                &["color"][..],
                &[][..],
                Color::from_rgb(0.3, 0.7, 0.3),
            ),
        ];

        // Generate 200 nodes in a grid
        let cols = 15;
        let spacing_x = 220.0;
        let spacing_y = 120.0;
        let mut nodes = Vec::with_capacity(200);
        for i in 0..200 {
            let template = &node_templates[i % node_templates.len()];
            let col = i % cols;
            let row = i / cols;
            nodes.push(Node {
                name: format!("{} {}", template.0, i),
                position: Point::new(col as f32 * spacing_x, row as f32 * spacing_y),
                inputs: template.1.iter().map(|s| (*s).into()).collect(),
                outputs: template.2.iter().map(|s| (*s).into()).collect(),
                color: template.3,
            });
        }

        // Connect each node to the next one (where both have output and input)
        let mut connections = Vec::new();
        for i in 0..199 {
            if !nodes[i].outputs.is_empty() && !nodes[i + 1].inputs.is_empty() {
                connections.push(Connection {
                    from_node: i,
                    from_pin: 0,
                    to_node: i + 1,
                    to_pin: 0,
                });
            }
        }

        Self {
            nodes,
            connections,
            translation: Vector::new(0.0, 0.0),
            scaling: 1.0,
            cache: canvas::Cache::default(),
        }
    }
}

impl NodeGraph {
    pub fn clear_cache(&self) {
        self.cache.clear();
    }

    /// Convert screen-local position to world coordinates.
    fn screen_to_world(&self, position: Point, bounds_size: Size) -> Point {
        let center = Vector::new(bounds_size.width / 2.0, bounds_size.height / 2.0);
        Point::new(
            (position.x - center.x) / self.scaling - self.translation.x,
            (position.y - center.y) / self.scaling - self.translation.y,
        )
    }

    fn node_at(&self, world_pos: Point) -> Option<usize> {
        // Iterate in reverse so top-most (last drawn) node is picked first
        self.nodes.iter().enumerate().rev().find_map(|(i, node)| {
            if node.bounds().contains(world_pos) {
                Some(i)
            } else {
                None
            }
        })
    }

    fn pin_at(&self, world_pos: Point) -> Option<PinId> {
        for (node_idx, node) in self.nodes.iter().enumerate() {
            for (pin_idx, _) in node.outputs.iter().enumerate() {
                let pin_pos = node.output_pin_position(pin_idx);
                if (world_pos.x - pin_pos.x).powi(2) + (world_pos.y - pin_pos.y).powi(2)
                    < (PIN_RADIUS * 2.0).powi(2)
                {
                    return Some(PinId {
                        node: node_idx,
                        index: pin_idx,
                        kind: PinKind::Output,
                    });
                }
            }
            for (pin_idx, _) in node.inputs.iter().enumerate() {
                let pin_pos = node.input_pin_position(pin_idx);
                if (world_pos.x - pin_pos.x).powi(2) + (world_pos.y - pin_pos.y).powi(2)
                    < (PIN_RADIUS * 2.0).powi(2)
                {
                    return Some(PinId {
                        node: node_idx,
                        index: pin_idx,
                        kind: PinKind::Input,
                    });
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    NodeMoved {
        index: usize,
        position: Point,
    },
    NodeMovedWithPan {
        index: usize,
        position: Point,
        pan_delta: Vector,
    },
    ConnectionAdded(Connection),
    Translated(Vector),
    Scaled(f32, Vector),
}

/// Returns a pan delta when the cursor is near the canvas edges.
fn auto_pan_delta(cursor_pos: Point, canvas_size: Size) -> Vector {
    let mut delta = Vector::new(0.0, 0.0);
    if cursor_pos.x < AUTO_PAN_MARGIN {
        delta.x = AUTO_PAN_SPEED;
    } else if cursor_pos.x > canvas_size.width - AUTO_PAN_MARGIN {
        delta.x = -AUTO_PAN_SPEED;
    }
    if cursor_pos.y < AUTO_PAN_MARGIN {
        delta.y = AUTO_PAN_SPEED;
    } else if cursor_pos.y > canvas_size.height - AUTO_PAN_MARGIN {
        delta.y = -AUTO_PAN_SPEED;
    }
    delta
}

#[derive(Default)]
pub enum Interaction {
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
    ConnectingPin {
        from: PinId,
        cursor_world: Point,
    },
}

impl canvas::Program<Message> for NodeGraph {
    type State = Interaction;

    fn update(
        &self,
        state: &mut Interaction,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        // Handle release events even when cursor is outside bounds,
        // otherwise we get stuck in drag/pan mode.
        if cursor.position_in(bounds).is_none() {
            if let Event::Mouse(
                mouse::Event::ButtonReleased(mouse::Button::Left)
                | mouse::Event::ButtonReleased(mouse::Button::Right)
                | mouse::Event::ButtonReleased(mouse::Button::Middle),
            ) = event
            {
                *state = Interaction::None;
                return Some(canvas::Action::capture());
            }
            return None;
        }
        let cursor_pos = cursor.position_in(bounds).unwrap();
        let world_pos = self.screen_to_world(cursor_pos, bounds.size());

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                // Check pins first (more precise target)
                if let Some(pin) = self.pin_at(world_pos) {
                    if pin.kind == PinKind::Output {
                        *state = Interaction::ConnectingPin {
                            from: pin,
                            cursor_world: world_pos,
                        };
                        return Some(canvas::Action::capture());
                    }
                }
                // Then check nodes
                if let Some(index) = self.node_at(world_pos) {
                    let offset = Vector::new(
                        self.nodes[index].position.x - world_pos.x,
                        self.nodes[index].position.y - world_pos.y,
                    );
                    *state = Interaction::DraggingNode { index, offset };
                    return Some(canvas::Action::capture());
                }
                None
            }

            Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Right | mouse::Button::Middle,
            )) => {
                *state = Interaction::Panning {
                    start: cursor_pos,
                    original_translation: self.translation,
                };
                Some(canvas::Action::capture())
            }

            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                match state {
                    Interaction::DraggingNode { index, offset } => {
                        // Auto-pan when cursor is near canvas edges
                        let pan = auto_pan_delta(cursor_pos, bounds.size());
                        let new_pos = Point::new(world_pos.x + offset.x, world_pos.y + offset.y);
                        if pan.x != 0.0 || pan.y != 0.0 {
                            Some(
                                canvas::Action::publish(Message::NodeMovedWithPan {
                                    index: *index,
                                    position: new_pos,
                                    pan_delta: pan,
                                })
                                .and_capture(),
                            )
                        } else {
                            Some(
                                canvas::Action::publish(Message::NodeMoved {
                                    index: *index,
                                    position: new_pos,
                                })
                                .and_capture(),
                            )
                        }
                    }
                    Interaction::Panning {
                        start,
                        original_translation,
                    } => {
                        let delta = cursor_pos - *start;
                        let new_translation = *original_translation
                            + Vector::new(delta.x / self.scaling, delta.y / self.scaling);
                        Some(
                            canvas::Action::publish(Message::Translated(new_translation))
                                .and_capture(),
                        )
                    }
                    Interaction::ConnectingPin { cursor_world, .. } => {
                        *cursor_world = world_pos;
                        Some(canvas::Action::request_redraw())
                    }
                    Interaction::None => None,
                }
            }

            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Interaction::ConnectingPin { from, .. } = state {
                    // Check if we released on an input pin
                    if let Some(target) = self.pin_at(world_pos) {
                        if target.kind == PinKind::Input && target.node != from.node {
                            let connection = Connection {
                                from_node: from.node,
                                from_pin: from.index,
                                to_node: target.node,
                                to_pin: target.index,
                            };
                            *state = Interaction::None;
                            return Some(canvas::Action::publish(Message::ConnectionAdded(
                                connection,
                            )));
                        }
                    }
                }
                *state = Interaction::None;
                Some(canvas::Action::request_redraw())
            }

            Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Right | mouse::Button::Middle,
            )) => {
                *state = Interaction::None;
                Some(canvas::Action::capture())
            }

            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let scroll_y = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y / 30.0,
                };

                let old_scaling = self.scaling;
                let new_scaling =
                    (self.scaling * (1.0 + scroll_y / 10.0)).clamp(MIN_SCALING, MAX_SCALING);

                let cursor_to_center =
                    cursor_pos - Point::new(bounds.width / 2.0, bounds.height / 2.0);
                let factor = new_scaling - old_scaling;
                let new_translation = self.translation
                    - Vector::new(
                        cursor_to_center.x * factor / (old_scaling * old_scaling),
                        cursor_to_center.y * factor / (old_scaling * old_scaling),
                    );

                Some(
                    canvas::Action::publish(Message::Scaled(new_scaling, new_translation))
                        .and_capture(),
                )
            }

            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Interaction,
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry<iced::Renderer>> {
        let center = Vector::new(bounds.width / 2.0, bounds.height / 2.0);

        let content = self.cache.draw(renderer, bounds.size(), |frame| {
            // Background
            frame.fill_rectangle(
                Point::ORIGIN,
                bounds.size(),
                Color::from_rgb(0.12, 0.12, 0.12),
            );

            frame.with_save(|frame| {
                frame.translate(center);
                frame.scale(self.scaling);
                frame.translate(self.translation);

                let viewport = visible_rect(self.translation, self.scaling, bounds.size());

                // Grid: skip when zoomed out too far (too many lines)
                if self.scaling > 0.3 {
                    draw_grid(frame, self, bounds.size());
                }

                // Draw connections (only if at least one endpoint is visible)
                for connection in &self.connections {
                    let from =
                        self.nodes[connection.from_node].output_pin_position(connection.from_pin);
                    let to = self.nodes[connection.to_node].input_pin_position(connection.to_pin);
                    let wire_bounds = Rectangle::new(
                        Point::new(from.x.min(to.x), from.y.min(to.y)),
                        Size::new((from.x - to.x).abs(), (from.y - to.y).abs()),
                    );
                    if rectangles_overlap(&wire_bounds, &viewport) {
                        draw_connection(frame, self, connection);
                    }
                }

                // Draw only visible nodes
                let show_labels = self.scaling > 0.4;
                for node in &self.nodes {
                    if rectangles_overlap(&node.bounds(), &viewport) {
                        draw_node(frame, node, show_labels);
                    }
                }
            });
        });

        // Overlay layer (not cached): in-progress connection wire, hover effects
        let overlay = {
            let mut frame = canvas::Frame::new(renderer, bounds.size());
            frame.with_save(|frame| {
                frame.translate(center);
                frame.scale(self.scaling);
                frame.translate(self.translation);

                if let Interaction::ConnectingPin { from, cursor_world } = state {
                    let start = self.nodes[from.node].output_pin_position(from.index);
                    draw_wire(
                        frame,
                        start,
                        *cursor_world,
                        Color::from_rgba(1.0, 1.0, 1.0, 0.6),
                    );
                }

                // Highlight hovered pin
                if let Some(cursor_pos) = cursor.position_in(bounds) {
                    let world_pos = self.screen_to_world(cursor_pos, bounds.size());
                    if let Some(pin) = self.pin_at(world_pos) {
                        let pos = match pin.kind {
                            PinKind::Input => self.nodes[pin.node].input_pin_position(pin.index),
                            PinKind::Output => self.nodes[pin.node].output_pin_position(pin.index),
                        };
                        let highlight = canvas::Path::circle(pos, PIN_RADIUS + 2.0);
                        frame.stroke(
                            &highlight,
                            canvas::Stroke::default()
                                .with_width(1.5)
                                .with_color(Color::WHITE),
                        );
                    }
                }
            });
            frame.into_geometry()
        };

        vec![content, overlay]
    }

    fn mouse_interaction(
        &self,
        state: &Interaction,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match state {
            Interaction::DraggingNode { .. } => mouse::Interaction::Grabbing,
            Interaction::Panning { .. } => mouse::Interaction::Grabbing,
            Interaction::ConnectingPin { .. } => mouse::Interaction::Crosshair,
            Interaction::None => {
                if let Some(cursor_pos) = cursor.position_in(bounds) {
                    let world_pos = self.screen_to_world(cursor_pos, bounds.size());
                    if self.pin_at(world_pos).is_some() {
                        mouse::Interaction::Crosshair
                    } else if self.node_at(world_pos).is_some() {
                        mouse::Interaction::Grab
                    } else {
                        mouse::Interaction::default()
                    }
                } else {
                    mouse::Interaction::default()
                }
            }
        }
    }
}

fn draw_grid(frame: &mut canvas::Frame, graph: &NodeGraph, size: Size) {
    let visible_width = size.width / graph.scaling;
    let visible_height = size.height / graph.scaling;
    let left = -graph.translation.x - visible_width / 2.0;
    let top = -graph.translation.y - visible_height / 2.0;

    let grid_color = Color::from_rgb(0.18, 0.18, 0.18);
    let stroke = canvas::Stroke::default()
        .with_width(1.0)
        .with_color(grid_color);

    let start_x = (left / GRID_SPACING).floor() as i32;
    let end_x = ((left + visible_width) / GRID_SPACING).ceil() as i32;
    let start_y = (top / GRID_SPACING).floor() as i32;
    let end_y = ((top + visible_height) / GRID_SPACING).ceil() as i32;

    for i in start_x..=end_x {
        let x = i as f32 * GRID_SPACING;
        let line = canvas::Path::line(Point::new(x, top), Point::new(x, top + visible_height));
        frame.stroke(&line, stroke.clone());
    }
    for i in start_y..=end_y {
        let y = i as f32 * GRID_SPACING;
        let line = canvas::Path::line(Point::new(left, y), Point::new(left + visible_width, y));
        frame.stroke(&line, stroke.clone());
    }
}

fn draw_node(frame: &mut canvas::Frame, node: &Node, show_labels: bool) {
    let height = node.height();
    let bounds = Rectangle::new(node.position, Size::new(NODE_WIDTH, height));

    // Body background (full rounded rect)
    let body = canvas::Path::rounded_rectangle(
        bounds.position(),
        bounds.size(),
        NODE_CORNER_RADIUS.into(),
    );
    frame.fill(&body, Color::from_rgb(0.2, 0.2, 0.22));

    // Header (plain rect, clipped by the rounded body underneath)
    frame.fill_rectangle(
        bounds.position(),
        Size::new(NODE_WIDTH, NODE_HEADER_HEIGHT),
        node.color,
    );

    // Outline
    frame.stroke(
        &body,
        canvas::Stroke::default()
            .with_width(1.0)
            .with_color(Color::from_rgb(0.35, 0.35, 0.38)),
    );

    // Title text
    if show_labels {
        frame.fill_text(canvas::Text {
            content: node.name.clone(),
            position: Point::new(
                node.position.x + NODE_WIDTH / 2.0,
                node.position.y + NODE_HEADER_HEIGHT / 2.0,
            ),
            color: Color::WHITE,
            size: 11.0.into(),
            align_x: iced::alignment::Horizontal::Center.into(),
            align_y: iced::alignment::Vertical::Center,
            ..canvas::Text::default()
        });
    }

    // Input pins
    for (i, label) in node.inputs.iter().enumerate() {
        let pos = node.input_pin_position(i);
        let pin = canvas::Path::circle(pos, PIN_RADIUS);
        frame.fill(&pin, Color::from_rgb(0.5, 0.7, 0.9));
        if show_labels {
            frame.fill_text(canvas::Text {
                content: label.clone(),
                position: Point::new(pos.x + PIN_RADIUS + 4.0, pos.y),
                color: Color::from_rgb(0.7, 0.7, 0.7),
                size: 10.0.into(),
                align_y: iced::alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        }
    }

    // Output pins
    for (i, label) in node.outputs.iter().enumerate() {
        let pos = node.output_pin_position(i);
        let pin = canvas::Path::circle(pos, PIN_RADIUS);
        frame.fill(&pin, Color::from_rgb(0.9, 0.6, 0.4));
        if show_labels {
            frame.fill_text(canvas::Text {
                content: label.clone(),
                position: Point::new(pos.x - PIN_RADIUS - 4.0, pos.y),
                color: Color::from_rgb(0.7, 0.7, 0.7),
                size: 10.0.into(),
                align_x: iced::alignment::Horizontal::Right.into(),
                align_y: iced::alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        }
    }
}

fn draw_connection(frame: &mut canvas::Frame, graph: &NodeGraph, connection: &Connection) {
    let start = graph.nodes[connection.from_node].output_pin_position(connection.from_pin);
    let end = graph.nodes[connection.to_node].input_pin_position(connection.to_pin);
    draw_wire(frame, start, end, Color::from_rgb(0.6, 0.6, 0.6));
}

fn draw_wire(frame: &mut canvas::Frame, start: Point, end: Point, color: Color) {
    let dx = (end.x - start.x).abs() * 0.5;
    let control_a = Point::new(start.x + dx, start.y);
    let control_b = Point::new(end.x - dx, end.y);

    let path = canvas::Path::new(|p| {
        p.move_to(start);
        p.bezier_curve_to(control_a, control_b, end);
    });

    frame.stroke(
        &path,
        canvas::Stroke::default().with_width(2.0).with_color(color),
    );
}
