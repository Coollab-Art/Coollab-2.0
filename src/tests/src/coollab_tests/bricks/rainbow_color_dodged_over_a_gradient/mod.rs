//! The shipped Color Dodge blend laying the Palette's rainbow, its hues changing from left to right,
//! over the Radial Gradient, black at the centre, white from half the image's height away. The
//! picture: black at the centre, the rainbow's colours brightening fast toward white as the gradient
//! lightens.

use super::rainbow_over_gradient;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    rainbow_over_gradient("Color Dodge Blend")
}
