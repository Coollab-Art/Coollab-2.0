//! `finishing`'s spray, its rules stepped at 240 Hz: each frame of 1/60 s is four substeps. The
//! last particle dies at the 27th substep after frame 0's, 27/240 seconds old, the third of frame
//! 7's four; the fourth counts it gone. The pool reads its counters back once a frame, those of
//! the frame's last substep - one readback a frame, not one a substep - so its event fires on
//! frame 7, though no substep finishing it is the frame's last.

use crate::Result;
use compiler::data_graph::*;
use slots::prelude::FrequencyValue;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    super::finishing::stopping_spray(
        Some(FrequencyValue(240.0)),
        super::finishing::Death::KillRule,
    )
}
