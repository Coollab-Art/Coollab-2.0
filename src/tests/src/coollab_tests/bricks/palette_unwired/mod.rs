//! The shipped Palette placed alone, nothing wired into its `t`: it places the Linear Gradient, so
//! the picture is one period of its rainbow across the image's height-wide band, held flat past
//! it, not its colour at 0 everywhere.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_chain(&["Palette"], &[], &[])
}
