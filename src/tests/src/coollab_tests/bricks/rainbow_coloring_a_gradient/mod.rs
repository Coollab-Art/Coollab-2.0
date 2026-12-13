//! The shipped Color blend laying the Palette's rainbow, its hues changing from left to right,
//! over the Radial Gradient, black at the centre, white from half the image's height away. The
//! picture: the rainbow's hues, dark at the centre and light at the edge: the gradient's luminance.

use super::rainbow_over_gradient;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    rainbow_over_gradient("Color Blend")
}
