use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Bundle, Encoding, IntWidth, MemberPath, Produces, SlotType};
use utils::{Result, internal_error};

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
    table_bundle: Bundle,
}

impl DtnSortOrder {
    /// Of the rows of a Table of `table`. Errs on a Bundle that is no Table.
    pub fn new(table: Bundle) -> Result<Self> {
        if !table.has_shared_extent() {
            return Err(internal_error!(
                "the rows of a Bundle whose members share no length are sorted"
            ));
        }
        Ok(Self {
            label: None,
            table: InputPin::new_typed("table", DataType::Slot(SlotType::bundle(table.clone()))),
            key: InputPin::new("key"),
            descending: InputPin::new("descending"),
            table_bundle: table,
        })
    }

    pub(crate) fn table_bundle(&self) -> &Bundle {
        &self.table_bundle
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
