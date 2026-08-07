use crate::ir::{
    InputPin, InputPinView, IntoIrNode, IrNode, IrNodeView, IrOutputPin, NodeIndex, OutputPin,
    OutputPinAddress, ConnectInto,
};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// A camera node that computes a view-projection matrix and world-space eye position
/// from spherical orbit parameters and a target look-at point.
#[derive(Debug, Clone, Default)]
pub struct IrnOrbitCamera {
    pub label: Option<String>,
    pub input_pins: OrbitCameraPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct OrbitCameraPins {
    pub orbit: InputPin<DtyVec3>,
    pub target: InputPin<DtyVec3>,
    pub render_size: InputPin<DtyImageSize>,
}

impl IrnOrbitCamera {
    pub fn new(
        orbit: impl ConnectInto<DtyVec3>,
        target: impl ConnectInto<DtyVec3>,
        render_size: impl ConnectInto<DtyImageSize>,
    ) -> Self {
        let (orbit_pin, _) = crate::ir::pin::connected_pin("orbit", orbit);
        let (target_pin, _) = crate::ir::pin::connected_pin("target", target);
        let (render_size_pin, _) = crate::ir::pin::connected_pin("render_size", render_size);

        Self {
            label: None,
            input_pins: OrbitCameraPins {
                orbit: orbit_pin,
                target: target_pin,
                render_size: render_size_pin,
            },
        }
    }
}

impl IrNodeView for IrnOrbitCamera {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![
            IrOutputPin::new("view_proj", DataType::Mat4),
            IrOutputPin::new("eye_pos", DataType::Vec3),
        ]
    }
}

pub struct OrbitCameraOutputs {
    pub view_proj: OutputPin<DtyMat4>,
    pub eye_pos: OutputPin<DtyVec3>,
}

impl IntoIrNode for IrnOrbitCamera {
    type Outputs = OrbitCameraOutputs;
    fn into_node(self) -> IrNode {
        IrNode::OrbitCamera(self)
    }
    fn make_outputs(base: NodeIndex, _node: &IrNode) -> Self::Outputs {
        OrbitCameraOutputs {
            view_proj: OutputPin::new(OutputPinAddress { node: base, output: 0 }),
            eye_pos: OutputPin::new(OutputPinAddress { node: base, output: 1 }),
        }
    }
}
