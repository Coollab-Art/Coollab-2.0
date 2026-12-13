//! The tall test pattern file through three shipped colour modifiers, the middle one always read
//! baked: Invert Color, then the Color Ramp at its default keys, black to white, of the negative's
//! lightness - baked, its alpha stored with it, premultiplied - then Invert Color again. The
//! picture: the pattern's lightness, inverted twice, as greys in the band it spans, and transparent
//! on its sides - the alpha of the file carried on by each modifier in turn, across the bake.

use super::{Modifier, pattern_through};
use crate::Result;
use crate::coollab_tests::Project;
use compiler::BakeSetting;

pub fn test() -> Result<Project> {
    pattern_through(&[
        Modifier {
            brick: "Invert Color",
            subject: "color",
            bake_setting: BakeSetting::Auto,
        },
        Modifier {
            brick: "Color Ramp",
            subject: "t",
            bake_setting: BakeSetting::Always,
        },
        Modifier {
            brick: "Invert Color",
            subject: "color",
            bake_setting: BakeSetting::Auto,
        },
    ])
}
