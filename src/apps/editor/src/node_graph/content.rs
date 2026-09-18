//! How Coollab's nodes look on the canvas: which pins they have, their title,
//! and the switcher's card-row body.

use super::switcher::draw_switcher_body;
use super::{GraphNode, connectable_inputs, first_image_input};
use compiler::isf::Metadata;
use compiler_frontend::nodeslib::NodesLibrary;
use egui::{Color32, Ui};
use egui_noodle::{
    ConnectionPolicy, InputId, InputSpec, NodeContent, NodeId, OutputId, OutputSpec,
};

pub(super) struct GraphContent<'a> {
    pub(super) library: &'a NodesLibrary,
}

/// Every node produces exactly one image, on this pin.
pub(super) const IMAGE_OUTPUT: OutputId = OutputId(0);

/// An ISF input is identified by nothing but its `NAME`, so its pin id is a
/// stable hash of that: reordering a shader's inputs moves no wires, and the
/// hash is FNV-1a, as `VariableId` uses, so it is the same across Rust
/// versions and across a save and a load. Renaming an input in the shader
/// does break its wires - there is no information to do better with. See
/// `176-ISF Pin Identity.md`.
pub(super) fn input_id(name: &str) -> InputId {
    InputId(utils::stable_hash(name))
}

impl NodeContent for GraphContent<'_> {
    type Node = GraphNode;

    fn inputs(&mut self, node: &GraphNode) -> Vec<InputSpec> {
        match node {
            GraphNode::Classical(classical) => {
                connectable_inputs(self.library, &classical.definition)
                    .iter()
                    .map(|blueprint| InputSpec {
                        id: input_id(&blueprint.NAME),
                        label: blueprint
                            .LABEL
                            .as_deref()
                            .unwrap_or(&blueprint.NAME)
                            .to_owned(),
                        color: pin_color_for(&blueprint.metadata),
                        policy: ConnectionPolicy::Single,
                    })
                    .collect()
            }
            GraphNode::Switcher(_) => Vec::new(),
        }
    }

    fn outputs(&mut self, node: &GraphNode) -> Vec<OutputSpec> {
        match node {
            // Both node kinds emit an image.
            GraphNode::Classical(_) | GraphNode::Switcher(_) => vec![OutputSpec {
                id: IMAGE_OUTPUT,
                label: "image".to_owned(),
                color: IMAGE_PIN_COLOR,
            }],
        }
    }

    fn title(&mut self, node: &GraphNode) -> String {
        match node {
            GraphNode::Classical(classical) => {
                if self.library.find(&classical.definition).is_some() {
                    classical.definition.name.clone()
                } else {
                    format!("{} (missing)", classical.definition.name)
                }
            }
            GraphNode::Switcher(_) => "Switcher".to_owned(),
        }
    }

    fn body(&mut self, ui: &mut Ui, id: NodeId, node: &mut GraphNode) {
        match node {
            GraphNode::Classical(_) => {}
            GraphNode::Switcher(switcher) => draw_switcher_body(ui, switcher, id, self.library),
        }
    }

    /// A node dropped on a wire takes the wire into its image input and hands
    /// its image on. A node with no image input cannot sit on a wire.
    fn splice_pins(&mut self, node: &GraphNode) -> Option<(InputId, OutputId)> {
        match node {
            GraphNode::Classical(classical) => Some((
                first_image_input(self.library, &classical.definition)?,
                IMAGE_OUTPUT,
            )),
            GraphNode::Switcher(_) => None,
        }
    }
}

const IMAGE_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0xb0);
const FLOAT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0x00);
const BOOL_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0xb0, 0x00);
const LONG_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x70, 0x00);
const POINT2D_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0x70, 0xb0);
const COLOR_PIN_COLOR: Color32 = Color32::from_rgb(0xff, 0xa5, 0x00);
const EVENT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
const AUDIO_PIN_COLOR: Color32 = Color32::from_rgb(0x6c, 0x5c, 0xe7);

fn pin_color_for(metadata: &Metadata) -> Color32 {
    match metadata {
        Metadata::Image {} => IMAGE_PIN_COLOR,
        Metadata::Float { .. } => FLOAT_PIN_COLOR,
        Metadata::Bool { .. } => BOOL_PIN_COLOR,
        Metadata::Long { .. } => LONG_PIN_COLOR,
        Metadata::Point2D { .. } => POINT2D_PIN_COLOR,
        Metadata::Color { .. } => COLOR_PIN_COLOR,
        Metadata::Event {} => EVENT_PIN_COLOR,
        Metadata::Audio { .. } | Metadata::AudioFFT { .. } => AUDIO_PIN_COLOR,
    }
}
