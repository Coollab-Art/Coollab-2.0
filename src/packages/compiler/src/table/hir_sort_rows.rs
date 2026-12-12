use super::{TABLE, member_of, rows_picked, same_table_spec, table_of};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{HirSortOrder, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyBool, DtyText, SortRuns};
use slots::Table;
use utils::Result;

/// Sorts the rows of a Table, whatever its columns, by its column named
/// `key`, ascending or `descending`, stably: built against the Table it is
/// placed on, as `HirKeepFirstRows` is, it computes the order once
/// (`HirSortOrder`), then gathers each column in it (`HirGatherElements`),
/// carrying the table-wide members through. The key is a value, so naming
/// another column sorts again with no recompile.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirSortRows {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub key: InputPin<DtyText>,
    pub descending: InputPin<DtyBool>,
    /// The Table it is built against.
    table_type: Table,
}

impl HirSortRows {
    /// Built against `table`, the type it is placed on.
    pub fn new(table: Table) -> Self {
        Self {
            label: None,
            table: InputPin::new_typed(TABLE, DataType::Slot(table.slot_type())),
            key: InputPin::new("key"),
            descending: InputPin::new("descending"),
            table_type: table,
        }
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![same_table_spec(
            "sorted",
            &self.table_type,
            &self.table.name,
        )]
    }
}

impl DataOutputNode for HirSortRows {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.table_type.slot_type())
    }
}

impl TypedHirNode for HirSortRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let table_type = &self.table_type;
        let order = {
            // A Table of any size, a CSV's.
            let mut order = HirSortOrder::new(table_type.clone(), SortRuns::InBackground);
            order.label = self.label.clone();
            order.table.connect(table.clone())?;
            order.key.connect(self.key.require_producer()?);
            order
                .descending
                .connect(self.descending.require_producer()?);
            graph.add_node(order)
        };
        table_of(graph, self.label.as_deref(), table_type, |graph, member| {
            let value = member_of(graph, table_type, &table, member)?;
            rows_picked(graph, self.label.as_deref(), member, value, order)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::ir::{HirConstant, HirParameterDyn};
    use crate::table::test_helpers::{column, count_of};
    use runtime::operations::prelude::OperationKind;
    use slots::{Member, SlotId, SlotType, ValueType};

    /// A Table of a column `word` of texts and `weight` of numbers, and a
    /// table-wide `rate`.
    fn words() -> Table {
        let rate = Member {
            id: SlotId::new("rate").unwrap(),
            slot_type: SlotType::single(ValueType::Number),
            role: None,
        };
        Table::new(
            vec![
                column("word", ValueType::Text),
                column("weight", ValueType::Number),
            ],
            vec![rate],
        )
        .unwrap()
    }

    /// The order is computed once, each column gathered in it, the
    /// table-wide value carried: the same Table out.
    #[test]
    fn sorting_any_table_gathers_each_column_in_one_order() {
        let table = words();
        let mut graph = HirGraph::new();
        let rows = graph.add_node(HirParameterDyn::new(0, DataType::Slot(table.slot_type())));
        let mut sorted = HirSortRows::new(table.clone());
        sorted.table.connect(rows).unwrap();
        sorted
            .key
            .connect(graph.add_node(HirConstant::new(slots::prelude::TextValue(
                "weight".to_owned(),
            ))));
        sorted
            .descending
            .connect(graph.add_node(HirConstant::new(slots::prelude::BoolValue(true))));
        let sorted = graph.add_node(sorted);
        assert_eq!(sorted.pin_type(), DataType::Slot(table.slot_type()).into());
        graph.set_output(sorted);
        assert_eq!(count_of(graph.clone(), OperationKind::SortOrder), 1);
        assert_eq!(
            count_of(graph, OperationKind::GatherElements),
            2,
            "one per column"
        );
    }
}
