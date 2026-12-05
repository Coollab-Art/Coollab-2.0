//! The shipped Sine alone, nothing wired into its `x`: previewed, it is the function of its `x`,
//! drawn as a plot - one period of a sine from 0 to 1, between -1 and 1.

use super::shipped_alone;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_alone("Sine", None, Vec::new())
}
