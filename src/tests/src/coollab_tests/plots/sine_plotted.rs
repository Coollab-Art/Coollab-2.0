//! The shipped Sine wired into a Plot, nothing wired into its `x`: passed as the function of its
//! `x`, drawn as a curve - one period of a sine from 0 to 1, between -1 and 1.

use super::shipped_drawn;
use crate::Result;
use crate::coollab_tests::Project;
use coollab_formats::DrawnBy;

pub fn test() -> Result<Project> {
    shipped_drawn("Sine", DrawnBy::Plot, None, Vec::new())
}
