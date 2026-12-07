//! A PNG wired into an ISF reading it by `textureLod` at level 2, into an image Output: an ISF
//! reads its base level whatever level it asks for, as VVISF, which has no mipmaps, does. The
//! picture: the test pattern, sharp - not blurred as a read of level 2 would show it.

use crate::Result;
use crate::coollab_tests::{INTO_ISF_SOURCE, Project, copied_scene, into_isf};

pub fn test() -> Result<Project> {
    into_isf(
        copied_scene(INTO_ISF_SOURCE, "test-images/test_pattern_small.png")?,
        "image",
        "src/coollab_tests/texture_lod.fs",
    )
}
