//! The shipped Noise wired into the `t` of the shipped Color Ramp, lifted, itself wired into the
//! image of the shipped Fractalize Colors, all at their defaults: cloudy greys from the ramp's
//! black to white, finer and finer detail averaged in Oklab, the space Fractalize Colors computes
//! in picked at runtime.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_chain(
        &["Noise", "Color Ramp", "Fractalize Colors"],
        &[(0, "main", 1, "t"), (1, "main", 2, "image")],
        &[],
    )
}
