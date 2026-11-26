use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::Encoding;
use utils::{Result, internal_error};

/// A column of `element`s on the GPU, as many as `length` says, its content
/// undefined (`OpUninitializedBuffer`): for a pass writing each element it
/// uses up to a count, which a zeroed buffer would clear over its whole
/// capacity for nothing. Given a `like` every step writes, it is a fresh
/// buffer every step, which its writer holds alone - never shared with
/// another of the same shape.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnUninitializedBuffer {
    pub label: Option<String>,
    pub element: Encoding,
    pub length: BufferLength,
    /// A buffer of any kind.
    pub like: InputPin<TypedAtConstruction>,
}

impl DtnUninitializedBuffer {
    /// A column of `length` `element`s, moving with `like`. Errs on an
    /// `element` no buffer stores, or a `like` that is no buffer.
    pub fn new(
        element: Encoding,
        length: BufferLength,
        like: OutputPin<TypedAtConstruction>,
    ) -> Result<Self> {
        buffer_element_size_in_bytes(&element)?;
        let like_type = like.data_type();
        if (like_type.as_slot())
            .and_then(|slot_type| slot_type.column_type())
            .is_none()
        {
            return Err(internal_error!(
                "a buffer sized like a {like_type}, not a buffer"
            ));
        }
        let mut buffer = Self {
            label: None,
            element,
            length,
            like: InputPin::new_typed("like", like_type),
        };
        buffer.like.connect(like)?;
        Ok(buffer)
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
