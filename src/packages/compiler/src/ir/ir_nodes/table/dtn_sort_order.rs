use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Encoding, IntWidth, MemberPath, Produces, Table};

/// The order that sorts the rows of `table` by its column named `key`,
/// ascending or `descending`, stably (`OpSortOrder`): the index of each row,
/// the first first, which `DtnGatherElements` gathers each column by. Any
/// of its columns may be the key, named as the frame runs.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnSortOrder {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub key: InputPin<DtyText>,
    pub descending: InputPin<DtyBool>,
    /// The Table it sorts.
    table_type: Table,
}

impl DtnSortOrder {
    /// Of the rows of a Table of `table`.
    pub fn new(table: Table) -> Self {
        Self {
            label: None,
            // Only its key column is read, which holds no encoding choice.
            table: InputPin::new_typed("table", DataType::Slot(table.slot_type()))
                .with_part_accepts(slots::Accepts::any()),
            key: InputPin::new("key"),
            descending: InputPin::new("descending"),
            table_type: table,
        }
    }

    pub(crate) fn table_type(&self) -> &Table {
        &self.table_type
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("order", DtyBuffer::<DtyInteger>::data_type()).with_produces(vec![
                (
                    MemberPath::root(),
                    Produces::Fixed(Encoding::Integer(IntWidth::I64)),
                ),
            ]),
        ]
    }
}

impl IntoIrNode for DtnSortOrder {
    fn into_node(self) -> IrNode {
        IrNode::SortOrder(Box::new(self))
    }
}

impl TypedDataNode for DtnSortOrder {
    type Outputs = OutputPin<DtyBuffer<DtyInteger>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
