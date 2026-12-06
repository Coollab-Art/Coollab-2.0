use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, IntoOutputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use utils::{Result, internal_error};

/// How many elements `buffer`, a buffer of any ValueType, holds (`OpElementCount`):
/// a Table's row count, read off one of its columns - a count, which a pass
/// dispatches or draws, only known on the GPU for a column the GPU counted.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirElementCount {
    pub label: Option<String>,
    pub buffer: InputPin<TypedAtConstruction>,
}

impl HirElementCount {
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
                .with_part_accepts(slots::AcceptedEncodings::Any),
        })
    }

    /// [`Self::new`] of the buffer `buffer` outputs, connected to it.
    pub fn of(buffer: impl IntoOutputPin) -> Result<Self> {
        let buffer = buffer.into_output_pin();
        let mut count = Self::new(buffer.pin_type().into_data_type()?)?;
        count.buffer.connect(buffer)?;
        Ok(count)
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", DataType::COUNT)]
    }
}

impl IntoIrNode for HirElementCount {
    fn into_node(self) -> IrNode {
        IrNode::ElementCount(self)
    }
}

impl TypedHirNode for HirElementCount {
    type Outputs = OutputPin<DtyCount>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
