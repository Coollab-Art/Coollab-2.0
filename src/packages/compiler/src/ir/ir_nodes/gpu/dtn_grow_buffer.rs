use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, OutputPins, TypedAtConstruction, same_as_pin};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::{Encoding, SlotType};
use utils::Result;

/// A column on the GPU whose storage holds at least `capacity` elements: the
/// one wired in when it already does, otherwise its elements in a bigger
/// one, zeros after them (`OpGrowBuffer`) - its output `output` - then how
/// many elements the one wired in had storage for (`previous_capacity`) and
/// how many it grew by (`grown_by`), `Integer`s. What a pool does to each of
/// its columns every step it might grow, its capacity read off them.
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
            // Copied as it is into the grown one.
            buffer: InputPin::new_typed(
                "buffer",
                DataType::Slot(SlotType::column_holding(&element)),
            )
            .with_part_accepts(slots::Accepts::any()),
            capacity: InputPin::new("capacity"),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    // In `OpGrowBuffer`'s output order.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.buffer.data_type())
                .with_part_produces(|_| same_as_pin(&self.buffer.name)),
            OutputPinSpec::new("previous_capacity", DataType::INTEGER),
            OutputPinSpec::new("grown_by", DataType::INTEGER),
        ]
    }
}

impl TypedDataNode for DtnGrowBuffer {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnGrowBuffer {
    fn into_node(self) -> IrNode {
        IrNode::GrowBuffer(self)
    }
}
