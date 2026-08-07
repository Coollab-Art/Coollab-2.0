use crate::ir::{
    AddressedOutputs, DataNode, ErasedOutputs, InputPin, IntoIrNode, IntoOutputPin, IrGraph,
    IrNode, NodeIndex, OutputPin, OutputPinAddress, OutputPinSpec, OutputPins, TypedDataNode,
};
use runtime::operations::prelude::*;
use utils::Result;

/// A view-projection matrix and world-space eye position, from spherical orbit
/// parameters (distance, azimuth, elevation) around a look-at target.
#[derive(Debug, Clone, DataNode)]
pub struct DtnOrbitCamera {
    pub label: Option<String>,
    pub orbit: InputPin<DtyVec3>,
    pub target: InputPin<DtyVec3>,
    pub render_size: InputPin<DtyImageSize>,
}

impl DtnOrbitCamera {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("view_proj", DataType::Mat4),
            OutputPinSpec::new("eye_pos", DataType::Vec3),
        ]
    }
}

/// Both outputs are statically typed and always present - the output *set* is
/// not build-time-variable - so `add_node` hands them back as named fields
/// rather than an `OutputPins` the caller has to look names up in.
pub struct OrbitCameraOutputs {
    pub view_proj: OutputPin<DtyMat4>,
    pub eye_pos: OutputPin<DtyVec3>,
}

impl OrbitCameraOutputs {
    fn at_node(node: NodeIndex) -> Self {
        Self {
            view_proj: OutputPin::new(OutputPinAddress { node, output: 0 }),
            eye_pos: OutputPin::new(OutputPinAddress { node, output: 1 }),
        }
    }
}

impl ErasedOutputs for OrbitCameraOutputs {
    fn erase(self) -> Result<OutputPins> {
        Ok(OutputPins::new(vec![
            ("view_proj".to_owned(), self.view_proj.into_output_pin()),
            ("eye_pos".to_owned(), self.eye_pos.into_output_pin()),
        ]))
    }
}

impl AddressedOutputs<DtnOrbitCamera> for OrbitCameraOutputs {
    type Handle = Self;
    fn at_address(index: NodeIndex, _node: &DtnOrbitCamera) -> Self::Handle {
        Self::at_node(index)
    }
}

impl IntoIrNode for DtnOrbitCamera {
    fn into_node(self) -> IrNode {
        IrNode::OrbitCamera(Box::new(self))
    }
}

impl TypedDataNode for DtnOrbitCamera {
    type Outputs = OrbitCameraOutputs;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        OrbitCameraOutputs::at_node(graph.push(self.into_node()))
    }
}
