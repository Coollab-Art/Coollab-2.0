use super::BufferLengthSlot;
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::{SlotType, Stored};
use utils::Result;

/// A column of zeros on the GPU, as many as `length` says, each stored as
/// `element`, the base for accumulation: a `Buffer` of `element`'s ValueType.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirZeroedBuffer {
    pub label: Option<String>,
    /// What the shader reading it declares its array of: a `Vector2` in `F32`
    /// for `array<vec2f>`.
    pub element: Stored,
    #[hir_node(pin_group)]
    pub(crate) length: BufferLengthSlot,
}

impl HirZeroedBuffer {
    /// Errs on an `element` no buffer stores.
    pub fn new(element: Stored, length: BufferLengthSlot) -> Result<Self> {
        buffer_element_size_in_bytes(&element)?;
        Ok(Self {
            label: None,
            element,
            length,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.data_type())
                .storing(self.element),
        ]
    }
}

impl DataOutputNode for HirZeroedBuffer {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::column_holding(&self.element.encoding()))
    }
}

impl TypedHirNode for HirZeroedBuffer {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirZeroedBuffer {
    fn into_node(self) -> IrNode {
        IrNode::ZeroedBuffer(self)
    }
}
