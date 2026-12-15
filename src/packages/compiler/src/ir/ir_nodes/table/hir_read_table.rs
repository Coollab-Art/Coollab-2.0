use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::{ColumnId, TableCellsSource};
use slots::{NamedTable, SlotId, Table};
use utils::{OptionExt, Result, ResultExt, internal_error, stable_hash};

/// The id of the column holding the member `member` of a named Table: the same in every table of
/// that name, so what one executable reads is found in any table its UiNode holds.
pub fn named_column_id(member: &SlotId) -> ColumnId {
    ColumnId::from_raw(stable_hash(member.as_str()))
}

/// Reads an authored table - from the simulation's tables store, or its own
/// constant cells (`OpReadTable`) - and outputs the Table, a Bundle of one
/// column per member (lowered to one operand per column), each read by its
/// column's id.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirReadTable {
    pub label: Option<String>,
    source: TableCellsSource,
    /// What it outputs: a Table of columns alone.
    table: Table,
    /// How each column of `table` is read, in its order.
    schema: Vec<TableColumn>,
}

impl HirReadTable {
    /// The table of `source`, its column `columns[i]` read as the member `i`
    /// of `table`. Errs on a member that is not a column, a column of a
    /// ValueType a table can't hold yet (`LeafType::column_storage`), or a
    /// number of ids other than the number of members.
    pub fn new(
        source: TableCellsSource,
        table: Table,
        columns: &[(ColumnId, String)],
    ) -> Result<Self> {
        if columns.len() != table.members().len() {
            return Err(internal_error!(
                "a Table of {} columns read from {} columns of a table",
                table.members().len(),
                columns.len()
            ));
        }
        let schema = table
            .members()
            .iter()
            .zip(columns)
            .map(|(member, (id, name))| {
                let column = member.slot_type.column_type().with_internal_context(|| {
                    format!("`{}`, a member of a Table, is not a column", member.id)
                })?;
                Ok(TableColumn {
                    id: *id,
                    name: name.clone(),
                    held: column
                        .column_storage()
                        .with_context(|| format!("in the column `{}`", member.id))?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            label: None,
            source,
            table,
            schema,
        })
    }

    /// The table of `source`, read by an input taking `named` (`KeyframeTable<T>`): its columns
    /// [`named_column_id`]'s.
    pub fn of_named(source: TableCellsSource, named: &NamedTable) -> Result<Self> {
        let table = (named.slot_type()?.as_table())
            .with_internal_context(|| format!("the {} is no Table", named.label()))?;
        let columns: Vec<(ColumnId, String)> = (named.columns()?.into_iter())
            .map(|(id, _, _)| (named_column_id(&id), id.to_string()))
            .collect();
        Self::new(source, table, &columns)
    }

    pub(crate) fn source(&self) -> &TableCellsSource {
        &self.source
    }

    pub(crate) fn schema(&self) -> &[TableColumn] {
        &self.schema
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // Each column in the encoding it is stored in (`LeafType::column_storage`).
        vec![
            OutputPinSpec::new("output", self.data_type())
                // A column no table holds errs in the schema.
                .with_part_held(|column| column.column_storage().ok()),
        ]
    }
}

impl DataOutputNode for HirReadTable {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.table.slot_type())
    }
}

impl TypedHirNode for HirReadTable {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirReadTable {
    fn into_node(self) -> IrNode {
        IrNode::ReadTable(Box::new(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::codegen_blocking;
    use runtime::TableId;
    use slots::{Member, SlotId, SlotType, ValueType};

    fn stored() -> TableCellsSource {
        TableCellsSource::Stored {
            table: TableId::from_raw(1),
        }
    }

    fn column(id: &str, value_type: ValueType) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type: SlotType::column_of(value_type),
            role: None,
        }
    }

    #[test]
    fn a_table_read_from_the_store_codegens_to_one_output_per_column() {
        let table = Table::new(
            vec![
                column("x", ValueType::Number),
                column("word", ValueType::Text),
            ],
            vec![],
        )
        .unwrap();
        let ids = [
            (ColumnId::from_raw(1), "x".to_owned()),
            (ColumnId::from_raw(2), "word".to_owned()),
        ];
        let mut graph = IrGraph::new();
        let read = graph.add_node(HirReadTable::new(stored(), table.clone(), &ids).unwrap());
        graph.set_output(read);
        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        assert_eq!(function.code.outputs.len(), 2);

        assert!(HirReadTable::new(stored(), table, &ids[..1]).is_err());
    }
}
