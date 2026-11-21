//! `finishing_of_age`'s spray with the shipped Never Die: its particles live forever, so the
//! built-in death never kills one and the pool never finishes - not on frame 301, which finishes
//! the pool whose particles live the default 5 seconds.

use crate::Result;
use compiler::data_graph::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    super::finishing::stopping_spray(None, super::finishing::Death::Never)
}
