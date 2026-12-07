//! The shipped Checkerboard wired into an ISF reading it by `textureLod` at level 2, into an image
//! Output: an ISF reads its base level whatever level it asks for, as VVISF, which has no mipmaps,
//! does, so the Checkerboard is composed into it as code, over one texel of the render size, and
//! nothing is baked with mips. The picture: the white squares of the checkerboard on transparent,
//! their edges sharp - not blurred over 4 pixels as a read of level 2 would show them.

use crate::Result;
use crate::coollab_tests::{INTO_ISF_SOURCE, Project, into_isf, shipped_brick};

pub fn test() -> Result<Project> {
    into_isf(
        shipped_brick(INTO_ISF_SOURCE, "Checkerboard")?,
        "main",
        "src/coollab_tests/texture_lod.fs",
    )
}
