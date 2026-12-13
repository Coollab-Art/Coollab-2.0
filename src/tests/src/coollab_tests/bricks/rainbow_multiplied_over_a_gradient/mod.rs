//! The shipped Multiply blend laying the Palette's rainbow, its hues changing from left to right,
//! over the Radial Gradient, black at the centre, white from half the image's height away. The
//! picture: black at the centre, the rainbow appearing as the gradient lightens, whole from half the
//! image's height away.

use super::rainbow_over_gradient;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    rainbow_over_gradient("Multiply Blend")
}
