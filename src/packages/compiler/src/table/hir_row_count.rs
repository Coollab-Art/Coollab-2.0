use super::{TABLE, member_of};
use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{HirElementCount, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyCount};
use slots::Table;
use utils::{OptionExt, Result, user_error};

/// How many rows a Table has: the element count of its first column (`HirElementCount`), a count
/// only known on the GPU for a Table the GPU counted.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirRowCount {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    /// The Table it is built against.
    table_type: Table,
}

impl HirRowCount {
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

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("count", DataType::COUNT)]
    }
}

impl TypedHirNode for HirRowCount {
    type Outputs = Result<OutputPin<DtyCount>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let first = (self.table_type.columns().next())
            .internal_context("a row count of a Table with no column")?;
        let column = member_of(graph, &self.table_type, &table, first)?;
        let mut count = HirElementCount::new(column.pin_type().into_data_type()?)?;
        count.label = self.label;
        count.buffer.connect(column)?;
        Ok(graph.add_node(count))
    }
}
