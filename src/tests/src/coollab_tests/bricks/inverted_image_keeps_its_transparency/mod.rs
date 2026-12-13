//! The tall test pattern file through the shipped Invert Color: the pattern's negative in the band
//! it spans, and transparent on its sides, where the file is transparent - the alpha of what is
//! lifted into a colour modifier's subject carried on through it, never composited over black
//! (which would invert into white sides). Invert Color's code knows nothing of alpha: it reads the
//! colour straight and returns an opaque one.

use super::{Modifier, pattern_through};
use crate::Result;
use crate::coollab_tests::Project;
use compiler::BakeSetting;

pub fn test() -> Result<Project> {
    pattern_through(&[Modifier {
        brick: "Invert Color",
        subject: "color",
        bake_setting: BakeSetting::Auto,
    }])
}
