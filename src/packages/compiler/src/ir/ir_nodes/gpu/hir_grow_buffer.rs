use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, OutputPins, TypedAtConstruction, same_as_pin};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::{SlotType, Stored};
use utils::Result;

/// A column on the GPU whose storage holds at least `capacity` elements: the
/// one wired in when it already does, otherwise its elements in a bigger
/// one, zeros after them (`OpGrowBuffer`) - its output `output` - then how
/// many elements the one wired in had storage for (`previous_capacity`) and
/// how many it grew by (`grown_by`), `Integer`s. What a pool does to each of
/// its columns every step it might grow, its capacity read off them.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirGrowBuffer {
    pub label: Option<String>,
    /// A column of `element`s, on the GPU.
    pub buffer: InputPin<TypedAtConstruction>,
    /// Known on the CPU.
    pub capacity: InputPin<DtyCount>,
}

impl HirGrowBuffer {
    /// Grows a column of `element`s. Errs on an `element` no buffer stores.
    pub fn new(element: Stored) -> Result<Self> {
        buffer_element_size_in_bytes(&element)?;
        Ok(Self {
            label: None,
            // Copied as it is into the grown one.
            buffer: InputPin::new_typed(
                "buffer",
                DataType::Slot(SlotType::column_holding(&element.encoding())),
            )
            .with_part_accepts(slots::AcceptedEncodings::Any),
            capacity: InputPin::new("capacity"),
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    // In `OpGrowBuffer`'s output order.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.buffer.pin_type())
                .with_part_produces(|_| same_as_pin(&self.buffer.name)),
            OutputPinSpec::new("previous_capacity", DataType::INTEGER),
            OutputPinSpec::new("grown_by", DataType::INTEGER),
        ]
    }
}

impl TypedHirNode for HirGrowBuffer {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirGrowBuffer {
    fn into_node(self) -> IrNode {
        IrNode::GrowBuffer(self)
    }
}
