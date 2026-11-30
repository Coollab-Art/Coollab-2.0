use super::{TABLE, member_of, rows_picked, table_of};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{HirPairRows, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyBuffer, DtyInteger};
use slots::{SlotId, Table, columns_added_produces};
use utils::Result;

/// Joins two Tables row by row - by their element ids when both have them,
/// else by their index, both then counting as many rows (`HirPairRows`, the
/// pairing of a UiNode applied to every row) - into a Table of the columns
/// of both, a column of `added` replacing one of `table` with its id
/// (`Table::with_columns_of`). Built against the two Tables it is placed
/// on; table-wide members are carried through, `added`'s replacing too.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirAddColumns {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub added: InputPin<TypedAtConstruction>,
    table_type: Table,
    added_type: Table,
    /// What it outputs: both merged.
    merged: Table,
}

impl HirAddColumns {
    /// Built against `table` and `added`, the types it is placed on. A user
    /// error when the two give two members one archetype part
    /// (`Table::with_columns_of`).
    pub fn new(table: Table, added: Table) -> Result<Self> {
        let merged = table.with_columns_of(&added)?;
        let pin = |name: &str, table: &Table| {
            InputPin::new_typed(name, DataType::Slot(table.slot_type()))
        };
        Ok(Self {
            label: None,
            table: pin(TABLE, &table),
            added: pin("added", &added),
            table_type: table,
            added_type: added,
            merged,
        })
    }

    /// Whether the member `member` of the merged Table is `added`'s.
    fn is_added(&self, member: &SlotId) -> bool {
        self.added_type
            .members()
            .iter()
            .any(|added| &added.id == member)
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]`
    // generates: each part produced as the input it comes from received it.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let produces = match (SlotId::new(&self.table.name), SlotId::new(&self.added.name)) {
            (Ok(base), Ok(columns_from)) => columns_added_produces(
                &self.merged.slot_type(),
                &self.added_type.slot_type(),
                &base,
                &columns_from,
            ),
            // Known at runtime only, for a pin no slot id names.
            _ => Vec::new(),
        };
        vec![OutputPinSpec::new("merged", self.data_type()).with_produces(produces)]
    }
}

impl DataOutputNode for HirAddColumns {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.merged.slot_type())
    }
}

impl TypedHirNode for HirAddColumns {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let added = self.added.require_producer()?;
        let paired = {
            let mut paired = HirPairRows::new(vec![
                (self.table.name.clone(), self.table_type.clone()),
                (self.added.name.clone(), self.added_type.clone()),
            ])?;
            paired.label = self.label.clone();
            for (pin, table) in paired.tables.iter_mut().zip([&table, &added]) {
                pin.connect(table.clone())?;
            }
            graph.add_node(paired)
        };
        let table_rows: OutputPin<DtyBuffer<DtyInteger>> = paired.at(0)?.try_typed()?;
        let added_rows: OutputPin<DtyBuffer<DtyInteger>> = paired.at(1)?.try_typed()?;
        table_of(
            graph,
            self.label.as_deref(),
            &self.merged,
            |graph, member| {
                let (table_type, from, rows) = if self.is_added(&member.id) {
                    (&self.added_type, &added, added_rows)
                } else {
                    (&self.table_type, &table, table_rows)
                };
                let value = member_of(graph, table_type, from, member)?;
                rows_picked(graph, self.label.as_deref(), member, value, rows)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::ir::HirParameterDyn;
    use crate::table::test_helpers::{column, count_of};
    use runtime::operations::prelude::OperationKind;
    use slots::{SlotType, ValueType};

    /// The second Table's `x` replaces the first's, its `size` comes after:
    /// the rows are paired once, each column gathered from its own Table.
    #[test]
    fn adding_columns_merges_the_two_tables() {
        let first = Table::new(
            vec![
                column("x", ValueType::Number),
                column("y", ValueType::Number),
            ],
            vec![],
        )
        .unwrap();
        let second = Table::new(
            vec![
                column("size", ValueType::Number),
                column("x", ValueType::Integer),
            ],
            vec![],
        )
        .unwrap();
        let mut graph = HirGraph::new();
        let parameter = |graph: &mut HirGraph, index, table: &Table| {
            graph.add_node(HirParameterDyn::new(
                index,
                DataType::Slot(table.slot_type()),
            ))
        };
        let mut merged = HirAddColumns::new(first.clone(), second.clone()).unwrap();
        merged
            .table
            .connect(parameter(&mut graph, 0, &first))
            .unwrap();
        merged
            .added
            .connect(parameter(&mut graph, 1, &second))
            .unwrap();
        let merged = graph.add_node(merged);
        let Some(SlotType::Bundle { bundle, .. }) = merged.pin_type().as_data_slot().cloned()
        else {
            panic!("columns are added into a Table");
        };
        let members: Vec<(String, SlotType)> = bundle
            .members()
            .iter()
            .map(|member| (member.id.to_string(), member.slot_type.clone()))
            .collect();
        let column_of = SlotType::column_of;
        assert_eq!(
            members,
            [
                ("x".to_owned(), column_of(ValueType::Integer)),
                ("y".to_owned(), column_of(ValueType::Number)),
                ("size".to_owned(), column_of(ValueType::Number)),
            ]
        );
        graph.set_output(merged);
        assert_eq!(count_of(graph.clone(), OperationKind::PairRows), 1);
        assert_eq!(count_of(graph, OperationKind::GatherElements), 3);
    }
}
