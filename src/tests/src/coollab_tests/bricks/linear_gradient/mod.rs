//! The shipped Linear Gradient alone, at its defaults: black at the left edge of its span to white
//! at its right, a horizontal ramp of greys evenly spaced to the eye, each level read as the grey
//! of that Oklab lightness.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_chain(&["Linear Gradient"], &[], &[])
}
