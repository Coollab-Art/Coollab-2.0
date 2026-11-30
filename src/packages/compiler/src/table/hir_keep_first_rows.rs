use super::{TABLE, column_made, member_label, member_of, same_table_spec, table_of};
use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{HirKeepFirstElements, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyInteger};
use slots::Table;
use slots::prelude::{IntegerValue, Value};
use utils::Result;

/// Keeps the first `count` rows of a Table, whatever its columns: built
/// against the Table it is placed on, it keeps the first elements of each
/// column (`HirKeepFirstElements`), carries the table-wide members through
/// as they are, and rebuilds the Table of the same type (`HirBundle`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirKeepFirstRows {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub count: InputPin<DtyInteger>,
    /// The Table it is built against.
    table_type: Table,
}

impl HirKeepFirstRows {
    pub const DEFAULT_COUNT: IntegerValue = IntegerValue(10);

    /// Built against `table`, the type it is placed on.
    pub fn new(table: Table) -> Self {
        Self {
            label: None,
            table: InputPin::new_typed(TABLE, DataType::Slot(table.slot_type())),
            count: InputPin::new("count").with_default(Value::Integer(Self::DEFAULT_COUNT)),
            table_type: table,
        }
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![same_table_spec("kept", &self.table_type, &self.table.name)]
    }
}

impl DynOutputNode for HirKeepFirstRows {
    fn pin_type(&self) -> PinType {
        DataType::Slot(self.table_type.slot_type()).into()
    }
}

impl TypedHirNode for HirKeepFirstRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let count = self.count.require_producer()?;
        let table_type = &self.table_type;
        table_of(graph, self.label.as_deref(), table_type, |graph, member| {
            let value = member_of(graph, table_type, &table, member)?;
            column_made(member, value, |column| {
                let mut first = HirKeepFirstElements::new(column.pin_type().into_data_type()?)?;
                first.label = member_label(self.label.as_deref(), member);
                first.buffer.connect(column)?;
                first.count.connect(count);
                Ok(graph.add_node(first))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{HirConstant, HirParameterDyn};
    use crate::table::test_helpers::column;
    use crate::test_utils::codegen_blocking;
    use runtime::operations::prelude::Operation;
    use slots::{Member, SlotId, SlotType, ValueType};

    /// Built against the Table it is placed on: each column is cut, a
    /// table-wide value passes through, and what comes out is a Table of
    /// the same type, one part per member.
    #[test]
    fn the_first_rows_of_any_table_cut_each_column_and_keep_its_values() {
        let rate = Member {
            id: SlotId::new("rate").unwrap(),
            slot_type: SlotType::single(ValueType::Number),
            role: None,
        };
        let table = Table::new(
            vec![
                column("weight", ValueType::Number),
                column("word", ValueType::Text),
            ],
            vec![rate],
        )
        .unwrap();
        let table_type = DataType::Slot(table.slot_type());
        let mut graph = IrGraph::new();
        let produced = graph.add_node(HirParameterDyn::new(0, table_type.clone()));
        let mut kept = HirKeepFirstRows::new(table);
        kept.table.connect(produced).unwrap();
        kept.count
            .connect(graph.add_node(HirConstant::new(slots::prelude::IntegerValue(2))));
        let kept = graph.add_node(kept).unwrap();
        assert_eq!(kept.pin_type(), table_type.into());
        graph.set_output(kept);

        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        let cuts = function
            .code
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::KeepFirstElements(_)))
            .count();
        assert_eq!(cuts, 2, "one per column");
        assert_eq!(function.code.outputs.len(), 3);
    }
}
