//! A Disk Brick wired into an ISF tinting its image, into an image Output: the ISF reads its image
//! as a function, so the Disk composes into its shader, drawn as a colour since the ISF reads
//! colours - whether the ISF reads it through its `IMG_` macros or a raw `texture2D`, which are
//! rewritten alike. The picture: an orange disk on transparent, centred, half the image's height
//! across (the Disk's default radius, 0.5, in a frame 2 high) - the white the Disk is drawn in,
//! tinted - its edge antialiased over one pixel.

use crate::Result;
use crate::coollab_tests::{INTO_ISF_SOURCE, Project, copied_scene, into_isf};

pub fn test_by_macro() -> Result<Project> {
    disk_into("src/coollab_tests/bricks/disk_into_isf/tint.fs")
}

pub fn test_by_texture2d() -> Result<Project> {
    disk_into("src/coollab_tests/bricks/disk_into_isf/texture2d.fs")
}

fn disk_into(isf: &str) -> Result<Project> {
    into_isf(
        copied_scene(
            INTO_ISF_SOURCE,
            "src/coollab_tests/bricks/disk_into_isf/disk.clbbrick",
        )?,
        "main",
        isf,
    )
}
