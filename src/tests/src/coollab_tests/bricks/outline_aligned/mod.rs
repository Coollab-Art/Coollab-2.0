//! Three shipped Disks side by side, each into the shipped Outline, a tenth of a unit thick, at
//! each `align`, screened into one image, the rings white. Left to right: `centered`, the ring
//! straddling the Disk's edge; `inside`, the ring within the disk, its outer edge the Disk's;
//! `outside`, the ring around the disk, its inner edge the Disk's.

use super::three_aligned;
use crate::Result;
use crate::coollab_tests::Project;
use slots::prelude::{LengthValue, Value};

pub fn test() -> Result<Project> {
    three_aligned("Outline", &[("thickness", Value::Length(LengthValue(0.1)))])
}
