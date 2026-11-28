use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction, same_as_pin};
use runtime::operations::prelude::*;
use slots::MemberPath;
use utils::{Result, internal_error};

/// The elements of `buffer`, a buffer of any kind - a Table's column - at
/// `indices`, in their order (`OpGatherElements`): a buffer of the same type,
/// in the encoding it received. What a Table's rows sorted, filtered or
/// paired with another's are made of, once the rows are chosen.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnGatherElements {
    pub label: Option<String>,
    pub buffer: InputPin<TypedAtConstruction>,
    pub indices: InputPin<DtyBuffer<DtyInteger>>,
}

impl DtnGatherElements {
    /// Of a buffer of `buffer_type`. Errs on another type.
    pub fn new(buffer_type: DataType) -> Result<Self> {
        if buffer_type
            .as_slot()
            .and_then(|slot_type| slot_type.column_type())
            .is_none()
        {
            return Err(internal_error!(
                "the elements of a {buffer_type} are gathered, not a buffer's"
            ));
        }
        Ok(Self {
            label: None,
            // Gathered as it is.
            buffer: InputPin::new_typed("buffer", buffer_type)
                .with_part_accepts(slots::Accepts::any()),
            indices: InputPin::new("indices"),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.data_type())
                .with_produces(vec![(MemberPath::root(), same_as_pin(&self.buffer.name))]),
        ]
    }
}

impl DynOutputNode for DtnGatherElements {
    fn data_type(&self) -> DataType {
        self.buffer.data_type()
    }
}

impl IntoIrNode for DtnGatherElements {
    fn into_node(self) -> IrNode {
        IrNode::GatherElements(self)
    }
}

impl TypedDataNode for DtnGatherElements {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
