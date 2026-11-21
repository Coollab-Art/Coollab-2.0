use super::{TABLE, member_of};
use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{DtnElementCount, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyCount};
use slots::Table;
use utils::{OptionExt, Result, user_error};

/// How many rows a Table has: the element count of its first column (`DtnElementCount`), a count
/// only known on the GPU for a Table the GPU counted.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnRowCount {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    /// The Table it is built against.
    table_type: Table,
}

impl DtnRowCount {
    /// Built against `table`, the type it is placed on. A user error on a Table with no column,
    /// which holds no rows to count.
    pub fn new(table: Table) -> Result<Self> {
        if table.columns().next().is_none() {
            return Err(
                user_error!("a Table with no column has no rows to count").fix("give it a column")
            );
        }
        Ok(Self {
            label: None,
            table: InputPin::new_typed(TABLE, DataType::Slot(table.slot_type())),
            table_type: table,
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("count", DataType::COUNT)]
    }
}

impl TypedDataNode for DtnRowCount {
    type Outputs = Result<OutputPin<DtyCount>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let first = (self.table_type.columns().next())
            .internal_context("a row count of a Table with no column")?;
        let column = member_of(graph, &self.table_type, &table, first)?;
        let mut count = DtnElementCount::new(column.data_type())?;
        count.label = self.label;
        count.buffer.connect(column)?;
        Ok(graph.add_node(count))
    }
}
