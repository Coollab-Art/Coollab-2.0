mod hir_scene;
pub mod model_parsing;
pub mod pbr_deferred;
pub mod wireframe;

pub use hir_scene::HirScene;

use crate::gpu_helpers::UniformFields;
use crate::pin::{InputPinGroup, OutputPin};
use runtime::operations::prelude::DtyPosition3D;
use slots::{CoordinateFrame, Encoding};
use utils::Result;

/// A point in the scene's frame, in meters, `Z` up: the camera's, a light's, a vertex's, a
/// G-buffer's. A model's are converted into it at load (`model_parsing`).
const WORLD_POSITION_ENCODING: Encoding = Encoding::Position3D {
    frame: CoordinateFrame::World,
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
