//! The shipped Noise wired into the image of the shipped Fractalize, both at their defaults:
//! cloudy greys, the noise's soft blobs overlaid with finer and finer detail, its grid nowhere to
//! be seen.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_chain(&["Noise", "Fractalize"], &[(0, "main", 1, "image")], &[])
}
