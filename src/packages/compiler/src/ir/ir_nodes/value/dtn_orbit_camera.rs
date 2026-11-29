use crate::data_graph::{DataNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;
use slots::InheritedRole;

/// A view-projection matrix and world-space eye position, from spherical orbit
/// parameters around a look-at target: `distance` away, turned `azimuth`
/// around the up axis from +Z towards +X, raised `elevation` above the horizon.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpOrbitCamera)]
pub struct DtnOrbitCamera {
    pub label: Option<String>,
    // TODO(Slots) a `Length`, once the length units are designed (`LengthUnit`).
    pub distance: InputPin<DtyNumber>,
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::Angle))]
    pub azimuth: InputPin<DtyAngle>,
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::Angle))]
    pub elevation: InputPin<DtyAngle>,
    // TODO(Slots) a world `Position3D` in its length unit, once the length units are designed (`LengthUnit`): until then a position value holds no encoding to declare.
    #[data_node(accepts = ::slots::Accepts::Any)]
    pub target: InputPin<DtyPosition3D>,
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
    // TODO(Slots) a world `Position3D` in its length unit, once the length units are designed (`LengthUnit`): until then a position value holds no encoding to declare.
    #[output(produces = ::slots::Produces::AtRuntime)]
    pub eye_pos: OutputPin<DtyPosition3D>,
    pub inv_view_proj: OutputPin<DtyMatrix4>,
}

impl_ir_node!(boxed DtnOrbitCamera => outputs OrbitCameraOutputs, OrbitCamera);
