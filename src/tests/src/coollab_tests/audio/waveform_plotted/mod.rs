//! The Waveform plotted, at 1.55 s: the last tenth of a second heard, its oldest sample at the left,
//! the kick at 1.5 s a burst halfway, decaying under the two sweeps summed.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::audio::{Heard, plotted};

pub fn test() -> Result<Project> {
    plotted(Heard::Waveform)
}
