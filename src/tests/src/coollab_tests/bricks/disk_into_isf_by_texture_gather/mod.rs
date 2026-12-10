//! A Disk Brick wired into the ISF of `isf_tests/atomic/texture_gather.fs`, into an image Output:
//! the ISF gathers the texels of the disk baked into the texture it captures, and fetches them
//! through its read functions, which read that bake through the region it spans. The two agree
//! only where the texture's texels span the uv the gather reads over as the region the read
//! functions map: the picture is the white disk of `disk_into_isf`, centred, half the image's
//! height across, over opaque black, with no magenta pixel, which a cell where they disagree
//! shows.

use crate::Result;
use crate::coollab_tests::{INTO_ISF_SOURCE, Project, copied_scene, into_isf};

pub fn test() -> Result<Project> {
    into_isf(
        copied_scene(INTO_ISF_SOURCE, "src/coollab_tests/bricks/disk.clbbrick")?,
        "main",
        "src/isf_tests/atomic/texture_gather.fs",
    )
}
