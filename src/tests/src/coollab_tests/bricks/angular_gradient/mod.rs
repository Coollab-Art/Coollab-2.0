//! The shipped Angular Gradient alone, at its defaults: around the centre, from black along the
//! positive x axis counterclockwise to white, which meets the black there along a hard edge.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_chain(&["Angular Gradient"], &[], &[])
}
