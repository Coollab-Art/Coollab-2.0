use crate::ir::{DataNode, impl_ir_node};
use runtime::operations::prelude::*;

/// The ambient wall-clock date.
#[derive(Debug, Clone, DataNode)]
pub struct DtnCurrentDate;

impl_ir_node!(DtnCurrentDate => Date, CurrentDate);
