//! The shipped Color Ramp alone, from red at 0.4 to blue at 0.6, repeated back and forth beyond
//! them: across the image, red and blue stripes blending into each other, each blue edge meeting a
//! blue one, not the two ends held flat.

use super::color_ramp_unwired::red_to_blue_alone;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    red_to_blue_alone((0.4, 0.6), (2, "ping_pong"))
}
