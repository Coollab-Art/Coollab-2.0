//! The shipped Noise, a Percentage of a position, wired into the shipped Dithering ISF's Offset,
//! dithering the shipped Linear Gradient: lifted, the Noise is read at the point the ISF is
//! evaluated at, so the Offset varies across the image. The picture: the gradient, dark on the
//! left, dithered black and white by a Bayer pattern, white on its right half; on its left half
//! the dithering broken into the Noise's blotches, a quarter of the image's height across, whiter
//! where the Noise is high.

use super::into_dithering_offset;
use crate::Result;
use crate::coollab_tests::{Project, shipped_brick};

pub fn test() -> Result<Project> {
    into_dithering_offset(
        |offset_source| shipped_brick(offset_source, "Noise"),
        Vec::new(),
        |_, _| Ok(Vec::new()),
    )
}
