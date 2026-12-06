//! The shipped Checkerboard wired into an ISF blurring it by `textureLod`, into an image Output:
//! the Checkerboard never reads its footprint, so it cannot filter itself; read at a level, it is
//! baked with mips, and the ISF reads the level it asks for. The picture: the white squares of
//! the checkerboard on transparent, their edges blurred over 4 pixels - not the sharp edges a read
//! ignoring the level would show.

use crate::Result;
use crate::coollab_tests::{INTO_ISF_SOURCE, Project, into_isf, shipped_brick};

pub fn test() -> Result<Project> {
    into_isf(
        shipped_brick(INTO_ISF_SOURCE, "Checkerboard")?,
        "main",
        "src/coollab_tests/bricks/checkerboard_into_isf_lod_blur/blur.fs",
    )
}
