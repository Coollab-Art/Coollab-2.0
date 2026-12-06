//! A PNG wired into an ISF blurring it by `textureLod`, into an image Output: the image gets its
//! mip levels, and the ISF reads the level it asks for. The picture: the test pattern blurred,
//! its colours still in place - not the sharp pattern a read ignoring the level would show.

use crate::Result;
use crate::coollab_tests::{INTO_ISF_SOURCE, Project, copied_scene, into_isf};

pub fn test() -> Result<Project> {
    into_isf(
        copied_scene(INTO_ISF_SOURCE, "test-images/test_pattern_small.png")?,
        "image",
        "src/coollab_tests/bricks/checkerboard_into_isf_lod_blur/blur.fs",
    )
}
