//! Three shipped Disks side by side, each into the shipped Soft Shape at a hardness of 80% - its
//! fade a fifth of a unit wide - at each `align`, screened into one image. Left to right:
//! `centered`, the fade straddling the Disk's edge, the disk looking its own size; `inside`, the
//! fade ending at the edge, a smaller solid core; `outside`, the fade starting at the edge, the
//! disk solid at its full radius and a halo around it.

use super::three_aligned;
use crate::Result;
use crate::coollab_tests::Project;
use slots::prelude::{PercentageValue, Value};

pub fn test() -> Result<Project> {
    three_aligned(
        "Soft Shape",
        &[("hardness", Value::Percentage(PercentageValue(0.8)))],
    )
}
