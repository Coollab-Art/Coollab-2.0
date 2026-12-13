//! The tall test pattern file into the `t` of the shipped Color Ramp, at its default keys: the
//! pattern's lightness ramped from black to white in the band it spans, and transparent on its
//! sides, where the file is transparent - a number read from a colour with alpha, by a modifier
//! computing a colour, carries that alpha on, as a colour subject does.

use super::{Modifier, pattern_through};
use crate::Result;
use crate::coollab_tests::Project;
use compiler::BakeSetting;

pub fn test() -> Result<Project> {
    pattern_through(&[Modifier {
        brick: "Color Ramp",
        subject: "t",
        bake_setting: BakeSetting::Auto,
    }])
}
