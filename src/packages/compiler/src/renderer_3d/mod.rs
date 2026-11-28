mod dtn_scene;
pub mod model_parsing;
pub mod pbr_deferred;
pub mod wireframe;

pub use dtn_scene::DtnScene;

use crate::gpu_helpers::UniformFields;
use crate::pin::{InputPinGroup, OutputPin};
use runtime::operations::prelude::DtyPosition3D;
use slots::{CoordinateSpace, Encoding, FloatWidth, LengthUnit};
use utils::Result;

/// A point in the scene's frame: the camera's, a light's, a G-buffer's.
// TODO(Slots) in the length unit a model's is, once the length units are
// designed (`LengthUnit`).
const WORLD_POSITION_ENCODING: Encoding = Encoding::Position3D {
    width: FloatWidth::F32,
    unit: LengthUnit::Meters,
    space: CoordinateSpace::World,
};

/// Feeds `pass`'s uniform field `eye_pos`, declared the world position it
/// holds.
fn connect_eye_pos(
    pass: &mut (impl UniformFields + InputPinGroup),
    eye_pos: OutputPin<DtyPosition3D>,
) -> Result<()> {
    pass.declare_uniform_field("eye_pos", WORLD_POSITION_ENCODING, None)?;
    pass.input_pin("eye_pos")?.connect(eye_pos)?;
    Ok(())
}
