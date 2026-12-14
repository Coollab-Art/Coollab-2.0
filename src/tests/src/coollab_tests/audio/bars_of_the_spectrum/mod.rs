//! The Spectrum drawn by the shipped Bars, at 1.55 s: 32 white bars rising from the middle, from
//! the lowest frequencies at the left to the highest at the right - the kick's lows a hump in the
//! left half, the sweep rising past 550 Hz its top, the one falling past 1.5 kHz a lone bar - and
//! none over the highs.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::audio::{Heard, drawn_by};

pub fn test() -> Result<Project> {
    drawn_by(Heard::Spectrum, &[("Bars", "f")])
}
