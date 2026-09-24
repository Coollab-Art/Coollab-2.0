//! How Coollab's nodes look on the canvas: which pins they have, their title,
//! and the switcher's card-row body.
//!
//! A node's pins are read off the definition the library holds, which *is* the
//! node the compiler will build. There is no second description of a node's
//! shape here to drift out of step with it. See `179-Nodes Library Prototypes.md`.

use super::switcher::draw_switcher_body;
use crate::command::CommandQueue;
use crate::document::{
    GraphNode, NodeId, definition_of, first_image_input, image_output_of, input_id, input_pins_of,
    output_id, output_pin_specs_of,
};
use compiler_frontend::nodeslib::NodesLibrary;
use egui::{Color32, Ui};
use egui_noodle::{ConnectionPolicy, InputId, InputSpec, NodeContent, OutputId, OutputSpec};
use runtime::operations::prelude::DataType;

/// The payload is read-only here, as `NodeContent` insists; a body that wants
/// to change something pushes a command, like the canvas does with its
/// events. That is the golden rule (`guidelines/editor.md`) enforced by the
/// type rather than asked for.
pub struct GraphContent<'a> {
    library: &'a NodesLibrary,
    commands: &'a mut CommandQueue,
}

impl<'a> GraphContent<'a> {
    pub fn new(library: &'a NodesLibrary, commands: &'a mut CommandQueue) -> Self {
        Self { library, commands }
    }
}

impl NodeContent for GraphContent<'_> {
    type Node = GraphNode;
    type Id = NodeId;

    fn inputs(&mut self, node: &GraphNode) -> Vec<InputSpec> {
        input_pins_of(self.library, &definition_of(node))
            .iter()
            .map(|pin| InputSpec {
                id: input_id(pin.name()),
                label: pin.label().to_owned(),
                color: pin_color_for(pin.data_type()),
                policy: ConnectionPolicy::Single,
            })
            .collect()
    }

    fn outputs(&mut self, node: &GraphNode) -> Vec<OutputSpec> {
        output_pin_specs_of(self.library, &definition_of(node))
            .iter()
            .map(|spec| OutputSpec {
                id: output_id(&spec.name),
                label: spec.name.clone(),
                color: pin_color_for(spec.data_type),
            })
            .collect()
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

    fn body(&mut self, ui: &mut Ui, id: NodeId, node: &GraphNode) {
        match node {
            GraphNode::Classical(_) => {}
            GraphNode::Switcher(switcher) => {
                draw_switcher_body(ui, switcher, id, self.library, self.commands)
            }
        }
    }

    /// A node dropped on a wire takes the wire into its image input and hands
    /// its image on. A node with no image input cannot sit on a wire.
    fn splice_pins(&mut self, node: &GraphNode) -> Option<(InputId, OutputId)> {
        let definition = definition_of(node);
        Some((
            first_image_input(self.library, &definition)?,
            image_output_of(self.library, &definition)?,
        ))
    }
}

const IMAGE_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0xb0);
const FLOAT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x00, 0x00);
const BOOL_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0xb0, 0x00);
const INT_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0x70, 0x00);
const VEC2_PIN_COLOR: Color32 = Color32::from_rgb(0x00, 0x70, 0xb0);
const COLOR_PIN_COLOR: Color32 = Color32::from_rgb(0xff, 0xa5, 0x00);
const OTHER_PIN_COLOR: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);

/// Keyed on the data type, so it colours any node's pins and not just an ISF's.
/// A bound catch-all rather than an exhaustive list: `DataType` has a long tail
/// of types no pin the user can see carries yet, and every one of them would
/// land on the same arm.
fn pin_color_for(data_type: DataType) -> Color32 {
    match data_type {
        DataType::Image => IMAGE_PIN_COLOR,
        DataType::Float => FLOAT_PIN_COLOR,
        DataType::Bool => BOOL_PIN_COLOR,
        DataType::Int => INT_PIN_COLOR,
        DataType::Vec2 => VEC2_PIN_COLOR,
        DataType::Color => COLOR_PIN_COLOR,
        _ => OTHER_PIN_COLOR,
    }
}
