//! The shipped Simplex Noise through a Math Expression, `1.0 - smoothstep(0.45, 0.55, a)`: the
//! expression lifted onto the noise wired into its input `a`, computed per pixel. The picture:
//! the noise's blobs turned black and white, white where the noise is low, with a soft edge a
//! few pixels wide between them - a map of islands, about as much white as black.

use super::{ROOT, placing};
use crate::Result;
use crate::coollab_tests::{Project, add_shipped_brick, image_output_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{ExpressionDeclaration, GRAPH_UI_NODE_PIN, UiNodeKind};
use runtime::NodeId;
use scene_format::{SceneId, Scenes};
use slots::ValueType;

pub fn test() -> Result<Project> {
    const NOISE: SceneId = SceneId::from_raw(1);
    let expression = UiNode::new(
        NodeId::new(0, utils::stable_hash("expression")),
        "Contours",
        UiNodeKind::Expression(ExpressionDeclaration {
            code: "1.0 - smoothstep(0.45, 0.55, a)".to_owned(),
            returns: ValueType::Number,
        }),
    );
    let nodes = vec![placing("Noise", NOISE), expression, image_output_node()?];
    let connections = vec![
        wire(0, "main", 1, "a")?,
        wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
    ];
    let mut scenes = Scenes::new();
    add_shipped_brick(&mut scenes, NOISE, "Simplex Noise")?;
    Ok(Project {
        graph: UiGraph::new(ROOT, nodes, connections),
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored::default(),
    })
}
