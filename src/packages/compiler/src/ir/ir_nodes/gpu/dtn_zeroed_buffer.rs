use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::prelude::{IntegerMetadata, ValueMetadata};
use slots::{Encoding, Shape, SimpleType, SlotType};
use utils::Result;

/// A column of `length` zeros on the GPU, each stored as `element`, the base
/// for accumulation: a `Buffer` of `element`'s kind.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpZeroedBuffer)]
#[data_node(no_default)]
pub struct DtnZeroedBuffer {
    pub label: Option<String>,
    /// What the shader reading it declares its array of: `Vector2(F32)` for
    /// `array<vec2f>`.
    pub element: Encoding,
    /// How many elements, at least one.
    pub length: InputPin<DtyInteger>,
}

impl DtnZeroedBuffer {
    /// Errs on an `element` no buffer stores.
    pub fn new(element: Encoding) -> Result<Self> {
        buffer_element_size_in_bytes(&element)?;
        let mut buffer = dtn_zeroed_buffer_with_pins!({ label: None, element });
        // A plugged variable starts here, which `Int`'s 0 is not.
        buffer.length = buffer
            .length
            .with_metadata(ValueMetadata::Integer(IntegerMetadata {
                default: 1,
                min: Some(1),
                max: None,
                steps: None,
            }));
        Ok(buffer)
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for DtnZeroedBuffer {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(SimpleType::shaped(
            self.element.kind(),
            Shape::Buffer,
        )))
    }
}

impl TypedDataNode for DtnZeroedBuffer {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnZeroedBuffer {
    fn into_node(self) -> IrNode {
        IrNode::ZeroedBuffer(self)
    }
}
