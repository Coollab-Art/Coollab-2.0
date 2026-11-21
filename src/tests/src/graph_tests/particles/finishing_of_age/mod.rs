//! `finishing`'s spray with no kill rule: its particles die of age alone, once as old as the
//! default lifetime, 5 seconds, which kills them through the same death a kill rule does - so the
//! pool finishes all the same. Those of frames 0 and 1 are both 5 seconds old at frame 300, whose
//! update kills the last of them; frame 301's step counts no particle, no birth and every spawner
//! ended: its event fires then, and on no other frame.

use crate::Result;
use compiler::data_graph::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    super::finishing::stopping_spray(None, super::finishing::Death::OfAge)
}
