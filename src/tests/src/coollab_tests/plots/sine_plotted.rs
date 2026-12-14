//! The shipped Sine wired into a Plot, nothing wired into its `x`: passed as the function of its
//! `x`, drawn as a curve - over 0 to 1, half of the Sine's default period of 2: rising from its
//! minimum 0 to its maximum 1, flat at both ends.

use super::shipped_drawn;
use crate::Result;
use crate::coollab_tests::Project;
use coollab_formats::DrawnBy;

pub fn test() -> Result<Project> {
    shipped_drawn("Sine", DrawnBy::Plot, None, Vec::new())
}
