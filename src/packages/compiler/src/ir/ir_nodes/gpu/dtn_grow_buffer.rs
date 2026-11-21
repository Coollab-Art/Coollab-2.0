use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::Encoding;
use utils::Result;

/// A column on the GPU whose storage holds at least `capacity` elements: the
/// one wired in when it already does, otherwise its elements in a bigger
/// one, zeros after them (`OpGrowBuffer`). What a pool does to each of its
/// columns every step it might grow.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnGrowBuffer {
    pub label: Option<String>,
    /// A column of `element`s, on the GPU.
    pub buffer: InputPin<TypedAtConstruction>,
    /// Known on the CPU.
    pub capacity: InputPin<DtyCount>,
}

impl DtnGrowBuffer {
    /// Grows a column of `element`s. Errs on an `element` no buffer stores.
    pub fn new(element: Encoding) -> Result<Self> {
        buffer_element_size_in_bytes(&element)?;
        Ok(Self {
            label: None,
            buffer: InputPin::new_typed("buffer", DataType::column_of(element.kind())),
            capacity: InputPin::new("capacity"),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for DtnGrowBuffer {
    fn data_type(&self) -> DataType {
        self.buffer.data_type()
    }
}

impl TypedDataNode for DtnGrowBuffer {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnGrowBuffer {
    fn into_node(self) -> IrNode {
        IrNode::GrowBuffer(self)
    }
}
