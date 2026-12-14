//! The time wired into the shipped Sine's `x`, the Sine into the shipped Dithering ISF's Offset,
//! dithering the shipped Linear Gradient: an ISF's number reads code as a Brick's does, the Sine
//! called by the function the ISF is, a single value of each frame. The picture: the gradient,
//! dark on the left, dithered black and white by a Bayer pattern, its threshold shifted by the
//! Sine at its defaults, `(1 - cos(pi t)) / 2`: at frame 30 (1/2 s, an Offset of 0.5) only its
//! left quarter dithered, the rest white; at frame 60 (1 s, an Offset of 1) all of it white.

use super::into_dithering_offset;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    into_dithering_offset("Sine", Some("x"))
}
