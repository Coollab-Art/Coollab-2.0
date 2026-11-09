use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

/// The ambient wall-clock date.
#[derive(Debug, Clone, DataNode)]
pub struct DtnCurrentDate;

impl_ir_node!(DtnCurrentDate => DtyDate, CurrentDate);
