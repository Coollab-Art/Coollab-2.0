use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use utils::{Result, internal_error};

/// How many elements `buffer`, a buffer of any kind, holds (`OpElementCount`):
/// a Table's row count, read off one of its columns - a count, which a pass
/// dispatches or draws, only known on the GPU for a column the GPU counted.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnElementCount {
    pub label: Option<String>,
    pub buffer: InputPin<TypedAtConstruction>,
}

impl DtnElementCount {
    /// An internal error when `buffer_type` is no buffer.
    pub fn new(buffer_type: DataType) -> Result<Self> {
        if buffer_type
            .as_slot()
            .and_then(|slot_type| slot_type.column_type())
            .is_none()
        {
            return Err(internal_error!(
                "the element count of a {buffer_type}, not a buffer"
            ));
        }
        Ok(Self {
            label: None,
            // Only its length is read.
            buffer: InputPin::new_typed("buffer", buffer_type)
                .with_part_accepts(slots::Accepts::any()),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for DtnElementCount {
    fn data_type(&self) -> DataType {
        DataType::COUNT
    }
}

impl IntoIrNode for DtnElementCount {
    fn into_node(self) -> IrNode {
        IrNode::ElementCount(self)
    }
}

impl TypedDataNode for DtnElementCount {
    type Outputs = OutputPin<DtyCount>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        OutputPin::new(graph.add_atomic(self).address)
    }
}
