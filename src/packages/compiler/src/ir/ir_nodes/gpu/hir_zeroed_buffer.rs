use super::BufferLengthSlot;
use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::{Encoding, MemberPath, Produces, SlotType};
use utils::Result;

/// A column of zeros on the GPU, as many as `length` says, each stored as
/// `element`, the base for accumulation: a `Buffer` of `element`'s ValueType.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirZeroedBuffer {
    pub label: Option<String>,
    /// What the shader reading it declares its array of: `Vector2(F32)` for
    /// `array<vec2f>`.
    pub element: Encoding,
    #[hir_node(pin_group)]
    pub(crate) length: BufferLengthSlot,
}

impl HirZeroedBuffer {
    /// Errs on an `element` no buffer stores.
    pub fn new(element: Encoding, length: BufferLengthSlot) -> Result<Self> {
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
            OutputPinSpec::new("output", self.pin_type())
                .with_produces(vec![(MemberPath::root(), Produces::Fixed(self.element))]),
        ]
    }
}

impl DynOutputNode for HirZeroedBuffer {
    fn pin_type(&self) -> PinType {
        DataType::Slot(SlotType::column_holding(&self.element)).into()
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
