//! The Spectrum drawn by the shipped Function to Curve then Curve to Shape, at 1.55 s: a thin
//! white line from the lowest frequencies at the left to the highest at the right, a hump for the
//! kick's lows, then the two sweeps' peaks.
//!
//! Its sources: the two Bricks placed by hand between the Spectrum and the image Output; and the
//! Spectrum wired straight into the Output, its wire going through them on its own
//! (`slots::Bridge`) - so both draw the same line.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::audio::{Heard, drawn_by, drawn_straight};

pub fn test_by_hand() -> Result<Project> {
    drawn_by(
        Heard::Spectrum,
        &[("Function to Curve", "f"), ("Curve to Shape", "curve")],
    )
}

pub fn test_straight() -> Result<Project> {
    drawn_straight(Heard::Spectrum)
}
