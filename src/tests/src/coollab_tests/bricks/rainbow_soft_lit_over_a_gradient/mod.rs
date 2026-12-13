//! The shipped Soft Light blend laying the Palette's rainbow, its hues changing from left to right,
//! over the Radial Gradient, black at the centre, white from half the image's height away. The
//! picture: the gradient tinted by the rainbow, its darks darker and its lights lighter where the
//! rainbow is.

use super::rainbow_over_gradient;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    rainbow_over_gradient("Soft Light Blend")
}
