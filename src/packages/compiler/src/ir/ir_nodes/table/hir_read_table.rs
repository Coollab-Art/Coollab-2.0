use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::{ColumnId, TableCells, TableId};
use slots::Table;
use std::sync::Arc;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// Reads an authored table from the simulation's tables store
/// (`OpReadTable`) and outputs the Table, a Bundle of one column per member
/// (lowered to one operand per column), each read by its column's id.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirReadTable {
    pub label: Option<String>,
    table_id: TableId,
    /// What it outputs: a Table of columns alone.
    table: Table,
    /// How each column of `table` is read, in its order.
    schema: Vec<TableColumn>,
    /// What it reads while the store lacks the table (`OpReadTable::absent`).
    absent: Arc<TableCells>,
}

impl HirReadTable {
    /// The table `table_id`, its column `columns[i]` read as the member `i`
    /// of `table`, `absent` while the store lacks it. Errs on a member that is
    /// not a column, a column of a ValueType a table can't hold yet
    /// (`LeafType::column_encoding`), or a number of ids other than the number
    /// of members.
    pub fn new(
        table_id: TableId,
        table: Table,
        columns: &[(ColumnId, String)],
        absent: TableCells,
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
                    encoding: column
                        .column_encoding()
                        .with_context(|| format!("in the column `{}`", member.id))?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            label: None,
            table_id,
            table,
            schema,
            absent: Arc::new(absent),
        })
    }

    pub(crate) fn table_id(&self) -> TableId {
        self.table_id
    }

    pub(crate) fn schema(&self) -> &[TableColumn] {
        &self.schema
    }

    pub(crate) fn absent(&self) -> &Arc<TableCells> {
        &self.absent
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // Each column in the encoding it is stored in (`LeafType::column_encoding`).
        vec![
            OutputPinSpec::new("output", self.data_type()).with_part_produces(|column| {
                column
                    .column_encoding()
                    .map_or(slots::Produces::AtRuntime, slots::Produces::Fixed)
            }),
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
    use slots::{Member, SlotId, SlotType, ValueType};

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
        let read = graph.add_node(
            HirReadTable::new(
                TableId::from_raw(1),
                table.clone(),
                &ids,
                TableCells::default(),
            )
            .unwrap(),
        );
        graph.set_output(read);
        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        assert_eq!(function.code.outputs.len(), 2);

        assert!(
            HirReadTable::new(
                TableId::from_raw(1),
                table,
                &ids[..1],
                TableCells::default()
            )
            .is_err()
        );
    }
}
