//! The shipped Radial Gradient alone, at its defaults: black at the centre, growing to white at
//! its radius, white past it, its greys evenly spaced to the eye.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_chain(&["Radial Gradient"], &[], &[])
}
