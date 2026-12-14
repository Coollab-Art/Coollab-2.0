//! The Spectrum plotted, at 1.55 s: the levels of the frequencies from 20 Hz at the left to 20 kHz at
//! the right - the kick's lows a hump, then two peaks, the sweep rising on the left channel near
//! 550 Hz and the one falling on the right near 1.5 kHz - and nothing over the highs.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::audio::{Heard, plotted};

pub fn test() -> Result<Project> {
    plotted(Heard::Spectrum)
}
