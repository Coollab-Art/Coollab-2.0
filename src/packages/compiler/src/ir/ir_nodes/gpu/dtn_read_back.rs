use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::ReadbackPlaceholder;
use runtime::operations::prelude::*;
use slots::Shape;
use utils::{Result, internal_error};

/// What the GPU computed, on the CPU (`OpReadBack`): a buffer - its counted
/// elements when the GPU counted them, a length the CPU then knows - a Table
/// of columns, every column read back in one job, so all of one step and of
/// one length, or a count, as an `Integer`, the one way a count becomes a
/// number the CPU reads. Its readback is a job: a `Live` pull shows the
/// latest one done (empty buffers or 0 before the first), an `Await` pull
/// waits for this step's.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnReadBack {
    pub label: Option<String>,
    pub data: InputPin<TypedAtConstruction>,
}

impl DtnReadBack {
    /// Reads back a `data_type`: a buffer, a Bundle of buffers - a Table
    /// with no table-wide member - or a count. Our bug otherwise.
    pub fn new(data_type: DataType) -> Result<Self> {
        placeholders(&data_type)?;
        Ok(Self {
            label: None,
            data: InputPin::new_typed("data", data_type),
        })
    }

    /// What a `Live` pull shows for each part read back before the first
    /// readback is done.
    pub(crate) fn placeholders(&self) -> Result<Vec<ReadbackPlaceholder>> {
        placeholders(&self.data.data_type())
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

/// What stands in for each part of a `data_type` read back before the first
/// readback: an empty buffer for each column, 0 for a count. Errs on any
/// other part.
fn placeholders(data_type: &DataType) -> Result<Vec<ReadbackPlaceholder>> {
    if *data_type == DataType::COUNT {
        return Ok(vec![ReadbackPlaceholder::ZeroInteger]);
    }
    let slot_type = data_type.as_slot().ok_or_else(|| {
        internal_error!("only buffers or a count are read back, not a {data_type}")
    })?;
    (slot_type.leaf_types().iter())
        .map(|leaf| match leaf.shape() {
            Shape::Buffer => Ok(ReadbackPlaceholder::EmptyBuffer(leaf.column_encoding()?)),
            Shape::Single | Shape::Image | Shape::Volume => Err(internal_error!(
                "only buffers or a count are read back, not a {data_type}, which holds a {leaf:?}"
            )),
        })
        .collect()
}

/// A buffer or a Table read back is the same type; a count, an integer.
impl DynOutputNode for DtnReadBack {
    fn data_type(&self) -> DataType {
        let data_type = self.data.data_type();
        if data_type == DataType::COUNT {
            DataType::INTEGER
        } else {
            data_type
        }
    }
}

impl IntoIrNode for DtnReadBack {
    fn into_node(self) -> IrNode {
        IrNode::ReadBack(self)
    }
}

impl TypedDataNode for DtnReadBack {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
