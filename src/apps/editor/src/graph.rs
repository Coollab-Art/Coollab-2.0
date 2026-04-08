use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub id: usize,
    pub label: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: usize,
    pub position: (f64, f64),
    pub title: String,
    pub color: String,
    pub inputs: Vec<Pin>,
    pub outputs: Vec<Pin>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Connection {
    pub from_node: usize,
    pub from_pin: usize,
    pub to_node: usize,
    pub to_pin: usize,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub connections: Vec<Connection>,
}

/// Layout constants for computing pin positions.
pub const NODE_WIDTH: f64 = 200.0;
pub const NODE_HEADER_HEIGHT: f64 = 32.0;
pub const PIN_ROW_HEIGHT: f64 = 28.0;

const COLORS: &[&str] = &[
    "#4a9eff", "#ff9f43", "#ee5a24", "#10ac84", "#6c5ce7", "#fd79a8", "#00cec9", "#e17055",
    "#0984e3", "#d63031",
];

pub fn demo_graph() -> Graph {
    let columns = 15;
    let node_count = 0;
    let spacing_x = 280.0;
    let spacing_y = 180.0;

    let nodes = (0..node_count)
        .map(|i| {
            let col = i % columns;
            let row = i / columns;
            Node {
                id: i,
                position: (col as f64 * spacing_x, row as f64 * spacing_y),
                title: format!("Node {i}"),
                color: COLORS[i % COLORS.len()].into(),
                inputs: vec![Pin {
                    id: 0,
                    label: "In".into(),
                }],
                outputs: vec![Pin {
                    id: 0,
                    label: "Out".into(),
                }],
            }
        })
        .collect();

    let connections = (0..node_count.saturating_sub(1))
        .map(|i| Connection {
            from_node: i,
            from_pin: 0,
            to_node: i + 1,
            to_pin: 0,
        })
        .collect();

    Graph { nodes, connections }
}
