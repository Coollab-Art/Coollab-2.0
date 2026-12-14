//! The Spectrum drawn by the shipped Function to Curve then Curve to Shape, at 1.55 s: a thin
//! white line from the lowest frequencies at the left to the highest at the right, a hump for the
//! kick's lows, then the two sweeps' peaks.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::audio::{Heard, drawn_by};

pub fn test() -> Result<Project> {
    drawn_by(
        Heard::Spectrum,
        &[("Function to Curve", "f"), ("Curve to Shape", "curve")],
    )
}
