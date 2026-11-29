use super::{TABLE, member_of, rows_picked, same_table_spec, table_of};
use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{DtnSortOrder, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyBool, DtyText};
use slots::Table;
use utils::Result;

/// Sorts the rows of a Table, whatever its columns, by its column named
/// `key`, ascending or `descending`, stably: built against the Table it is
/// placed on, as `DtnKeepFirstRows` is, it computes the order once
/// (`DtnSortOrder`), then gathers each column in it (`DtnGatherElements`),
/// carrying the table-wide members through. The key is a value, so naming
/// another column sorts again with no recompile.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnSortRows {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub key: InputPin<DtyText>,
    pub descending: InputPin<DtyBool>,
    /// The Table it is built against.
    table_type: Table,
}

impl DtnSortRows {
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

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![same_table_spec(
            "sorted",
            &self.table_type,
            &self.table.name,
        )]
    }
}

impl DynOutputNode for DtnSortRows {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.table_type.slot_type())
    }
}

impl TypedDataNode for DtnSortRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let table_type = &self.table_type;
        let order = {
            let mut order = DtnSortOrder::new(table_type.clone());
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
    use crate::data_graph::DataGraph;
    use crate::ir::{DtnConstant, DtnParameterDyn};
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
        let mut graph = DataGraph::new();
        let rows = graph.add_node(DtnParameterDyn::new(0, DataType::Slot(table.slot_type())));
        let mut sorted = DtnSortRows::new(table.clone());
        sorted.table.connect(rows).unwrap();
        sorted
            .key
            .connect(graph.add_node(DtnConstant::new(slots::prelude::TextValue(
                "weight".to_owned(),
            ))));
        sorted
            .descending
            .connect(graph.add_node(DtnConstant::new(slots::prelude::BoolValue(true))));
        let sorted = graph.add_node(sorted);
        assert_eq!(sorted.data_type(), DataType::Slot(table.slot_type()));
        graph.set_output(sorted);
        assert_eq!(count_of(graph.clone(), OperationKind::SortOrder), 1);
        assert_eq!(
            count_of(graph, OperationKind::GatherElements),
            2,
            "one per column"
        );
    }
}
