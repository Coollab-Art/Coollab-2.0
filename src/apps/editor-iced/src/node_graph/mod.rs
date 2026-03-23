mod widget;

use iced::{Color, Point, Size, Vector};

pub use widget::NodeGraphWidget;

const NODE_WIDTH: f32 = 150.0;
const NODE_HEADER_HEIGHT: f32 = 22.0;
const PIN_RADIUS: f32 = 5.0;
const MIN_SCALING: f32 = 0.2;
const MAX_SCALING: f32 = 3.0;
const GRID_SPACING: f32 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinId {
    pub node: usize,
    pub index: usize,
    pub kind: PinKind,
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

/// Height of each pin row (pin circle + spacing).
const PIN_ROW_HEIGHT: f32 = 20.0;
/// Vertical padding inside the pin body area.
const BODY_PADDING: f32 = 4.0;
/// Size of the "+" button that appears on hover.
const ADD_BUTTON_SIZE: f32 = 20.0;

impl Node {
    pub fn height(&self) -> f32 {
        let pin_count = self.inputs.len().max(self.outputs.len()).max(1);
        NODE_HEADER_HEIGHT
            + BODY_PADDING * 2.0
            + pin_count as f32 * PIN_ROW_HEIGHT
    }

    pub fn size(&self) -> Size {
        Size::new(NODE_WIDTH, self.height())
    }

    pub fn input_pin_position(&self, index: usize) -> Point {
        Point::new(
            self.position.x,
            self.position.y + NODE_HEADER_HEIGHT + BODY_PADDING + PIN_RADIUS + index as f32 * PIN_ROW_HEIGHT,
        )
    }

    pub fn output_pin_position(&self, index: usize) -> Point {
        Point::new(
            self.position.x + NODE_WIDTH,
            self.position.y + NODE_HEADER_HEIGHT + BODY_PADDING + PIN_RADIUS + index as f32 * PIN_ROW_HEIGHT,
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
}

impl Default for NodeGraph {
    fn default() -> Self {
        let node_templates = [
            ("UV Coordinates", &[][..], &["uv"][..], Color::from_rgb(0.2, 0.5, 0.8)),
            ("Noise", &["position", "scale"][..], &["value"][..], Color::from_rgb(0.6, 0.3, 0.7)),
            ("Color Mix", &["color A", "color B", "factor"][..], &["color"][..], Color::from_rgb(0.8, 0.4, 0.2)),
            ("Blur", &["image", "radius"][..], &["image"][..], Color::from_rgb(0.4, 0.6, 0.3)),
            ("Brightness", &["image", "amount"][..], &["image"][..], Color::from_rgb(0.7, 0.5, 0.2)),
            ("Gradient", &["start", "end"][..], &["color"][..], Color::from_rgb(0.3, 0.4, 0.8)),
            ("Transform", &["image", "offset", "scale"][..], &["image"][..], Color::from_rgb(0.5, 0.3, 0.6)),
            ("Output", &["color"][..], &[][..], Color::from_rgb(0.3, 0.7, 0.3)),
        ];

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

        // Connect nodes to their right neighbor in the grid
        let mut connections = Vec::new();
        for i in 0..nodes.len() {
            let col = i % cols;
            let right_neighbor = i + 1;
            if col + 1 < cols && right_neighbor < nodes.len()
                && !nodes[i].outputs.is_empty()
                && !nodes[right_neighbor].inputs.is_empty()
            {
                connections.push(Connection {
                    from_node: i,
                    from_pin: 0,
                    to_node: right_neighbor,
                    to_pin: 0,
                });
            }
        }

        Self {
            nodes,
            connections,
            translation: Vector::new(0.0, 0.0),
            scaling: 1.0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    NodeMoved { index: usize, position: Point },
    ConnectionAdded(Connection),
    NodeCreated { position: Point },
    Translated(Vector),
    Scaled(f32, Vector),
}
