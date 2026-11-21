use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::Placeholder;
use runtime::operations::prelude::*;
use utils::{Result, internal_error};

/// What the GPU computed, on the CPU (`OpReadBack`): a buffer - its counted
/// elements when the GPU counted them, a length the CPU then knows - or a
/// count, as an `Integer`, the one way a count becomes a number the CPU
/// reads. Its readback is a job: a `Live` pull shows the latest one done (an
/// empty buffer or 0 before the first), an `Await` pull waits for this
/// step's.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnReadBack {
    pub label: Option<String>,
    pub data: InputPin<TypedAtConstruction>,
}

impl DtnReadBack {
    /// Reads back a `data_type`, a buffer or a count: our bug otherwise.
    pub fn new(data_type: DataType) -> Result<Self> {
        let is_buffer = (data_type.as_slot()).is_some_and(|slot| slot.column_type().is_some());
        if !is_buffer && data_type != DataType::COUNT {
            return Err(internal_error!(
                "only a buffer or a count is read back, not a {data_type}"
            ));
        }
        Ok(Self {
            label: None,
            data: InputPin::new_typed("data", data_type),
        })
    }

    /// What a `Live` pull shows before the first readback is done.
    pub(crate) fn placeholder(&self) -> Result<Placeholder> {
        let data_type = self.data.data_type();
        if data_type == DataType::COUNT {
            return Ok(Placeholder::ZeroInteger);
        }
        let column = (data_type.as_slot())
            .and_then(|slot| slot.column_type())
            .ok_or_else(|| internal_error!("a readback of a {data_type}"))?;
        Ok(Placeholder::EmptyBuffer(column.column_encoding()?))
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

/// A buffer read back is the same column; a count, an integer.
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
