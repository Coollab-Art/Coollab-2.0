//! A Disk Brick wired into an ISF pixelating it by `texelFetch`, into an image Output: a function
//! has the render size as its pixel grid, which `textureSize` gives, and each fetch reads the
//! function at the centre of a texel of that grid. The picture: the white disk of `disk_into_isf`,
//! centred, half the image's height across, in blocks of 8x8 pixels.

use crate::Result;
use crate::coollab_tests::{INTO_ISF_SOURCE, Project, copied_scene, into_isf};

pub fn test() -> Result<Project> {
    into_isf(
        copied_scene(
            INTO_ISF_SOURCE,
            "src/coollab_tests/bricks/disk_into_isf/disk.clbbrick",
        )?,
        "main",
        "src/coollab_tests/bricks/disk_into_isf_by_texel_fetch/fetch.fs",
    )
}
