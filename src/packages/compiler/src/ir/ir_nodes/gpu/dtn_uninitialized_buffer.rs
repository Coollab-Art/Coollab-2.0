use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::Encoding;
use utils::{Result, internal_error};

/// A column of `element`s on the GPU, as many as `like` has storage for, its
/// content undefined (`OpUninitializedBuffer`): for a pass writing each
/// element it uses up to a count, which a zeroed buffer would clear over its
/// whole capacity for nothing. Given a `like` every step writes, it is a
/// fresh buffer every step, which its writer holds alone.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnUninitializedBuffer {
    pub label: Option<String>,
    pub element: Encoding,
    /// How many elements, from `like`'s capacity: as many by default.
    pub length: BufferLength,
    /// A buffer of any kind.
    pub like: InputPin<TypedAtConstruction>,
}

impl DtnUninitializedBuffer {
    /// A column of `element`s sized like a buffer of `like_type`. Errs on an
    /// `element` no buffer stores, or a `like_type` that is no buffer.
    pub fn new(element: Encoding, like_type: DataType) -> Result<Self> {
        buffer_element_size_in_bytes(&element)?;
        if (like_type.as_slot())
            .and_then(|slot_type| slot_type.column_type())
            .is_none()
        {
            return Err(internal_error!(
                "a buffer sized like a {like_type}, not a buffer"
            ));
        }
        Ok(Self {
            label: None,
            element,
            length: BufferLength::Like,
            like: InputPin::new_typed("like", like_type),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for DtnUninitializedBuffer {
    fn data_type(&self) -> DataType {
        DataType::column_of(self.element.kind())
    }
}

impl TypedDataNode for DtnUninitializedBuffer {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnUninitializedBuffer {
    fn into_node(self) -> IrNode {
        IrNode::UninitializedBuffer(self)
    }
}
