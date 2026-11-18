use slots::InheritedRole;
use crate::data_graph::{DataNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;

/// A view-projection matrix and world-space eye position, from spherical orbit
/// parameters (distance, azimuth, elevation) around a look-at target.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpOrbitCamera)]
pub struct DtnOrbitCamera {
    pub label: Option<String>,
    pub orbit: InputPin<DtyVector3>,
    pub target: InputPin<DtyVector3>,
    #[data_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
}

impl DtnOrbitCamera {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Both outputs are statically typed and always present - the output *set* is
/// not build-time-variable - so `add_node` hands them back as named fields
/// rather than an `OutputPins` the caller has to look names up in.
#[derive(StaticOutputs)]
pub struct OrbitCameraOutputs {
    pub view_proj: OutputPin<DtyMatrix4>,
    pub eye_pos: OutputPin<DtyVector3>,
    pub inv_view_proj: OutputPin<DtyMatrix4>,
}

impl_ir_node!(boxed DtnOrbitCamera => outputs OrbitCameraOutputs, OrbitCamera);
