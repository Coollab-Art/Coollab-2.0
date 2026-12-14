//! The Waveform drawn by the shipped Function to Curve then Curve to Shape, at 1.55 s: a thin
//! white oscilloscope trace of the last tenth of a second, the kick at 1.5 s a burst halfway,
//! decaying under the two sweeps summed.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::audio::{Heard, drawn_by};

pub fn test() -> Result<Project> {
    drawn_by(
        Heard::Waveform,
        &[("Function to Curve", "f"), ("Curve to Shape", "curve")],
    )
}
