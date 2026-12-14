//! The Waveform drawn by the shipped Bars, at 1.55 s: 32 white bars, up from the middle or down
//! from it, each a sample of the last tenth of a second, the kick at 1.5 s the tallest, halfway.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::audio::{Heard, drawn_by};

pub fn test() -> Result<Project> {
    drawn_by(Heard::Waveform, &[("Bars", "f")])
}
