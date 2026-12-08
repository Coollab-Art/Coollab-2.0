use super::TABLE;
use crate::BoundFunction;
use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::UpdateRate;
use crate::ir::{HirCall, HirForEachRow, IrGraph};
use crate::pin::{InputPin, InputPinGroup, OutputPinSpec, OutputPins, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::{BoundTypes, SlotId, Table};
use std::collections::BTreeMap;
use utils::{Result, ResultExt};

/// Calls a function - a scene fed to a function input - on each row of a
/// Table, built against the Table it is placed on: each input of the
/// function reads the member of the row standing for it
/// (`SlotType::row_source_for`), and each of its outputs is
/// gathered into a column, its outputs in the function's order. What a
/// Filter tells the rows it keeps with. Over a `HirForEachRow`, it takes the
/// Table on one pin, feeding every argument, and gives each column as an
/// output of its own.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirCallOnEachRow {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    /// The call made per row, its arguments not connected yet.
    #[hir_node(callees)]
    for_each_row: HirForEachRow,
    /// Its arguments reading the row: every input of the function but those
    /// playing an inherited role, which its caller fills.
    row_arguments: Vec<SlotId>,
}

impl HirCallOnEachRow {
    /// `function` called on each row of `table`. A user error when the
    /// function takes what no member of a row stands for, or gives what a
    /// column cannot hold.
    pub fn new(table: Table, function: &BoundFunction) -> Result<Self> {
        let call = HirCall::new(
            "on each row",
            &function.interface,
            &BoundTypes::default(),
            function.callee().clone(),
            UpdateRate::EveryFrame,
        )?;
        let rows = table.slot_type();
        function
            .interface
            .verify_reads_rows(Some(&rows))
            .fix("call a scene taking single values")?;
        let mut rows_read = BTreeMap::new();
        for input in function.interface.positional_inputs() {
            if let Some(read) = rows.row_read_for(&input.contract)? {
                rows_read.insert(input.contract.id.clone(), read);
            }
        }
        Ok(Self {
            label: None,
            table: InputPin::new_typed(TABLE, DataType::Slot(rows)),
            for_each_row: HirForEachRow::new(call, &rows_read)?,
            row_arguments: rows_read.into_keys().collect(),
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]`
    // generates: each column made on the CPU, in its fixed encoding.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.for_each_row
            .columns()
            .iter()
            .map(|column| {
                OutputPinSpec::new(
                    column.member.id.as_str(),
                    DataType::Slot(column.member.slot_type.clone()),
                )
                .holding(column.held)
            })
            .collect()
    }
}

impl TypedHirNode for HirCallOnEachRow {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let mut for_each_row = self.for_each_row;
        if let Some(label) = self.label {
            for_each_row.label = label;
        }
        for id in &self.row_arguments {
            for_each_row
                .input_pin(id.as_str())?
                .connect(table.clone())?;
        }
        for_each_row.add_split(graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::table::test_helpers::{column, doubling_x, x_and_y};
    use runtime::operations::prelude::Operation;
    use slots::ValueType;

    /// The function reads the member of its input's id, once per row, and
    /// its output is a column of what it gave.
    #[test]
    fn a_function_called_on_each_row_gives_a_column_per_output() {
        let mut graph = HirGraph::new();
        let (table, rows) = x_and_y(&mut graph);
        let mut called = HirCallOnEachRow::new(table, &doubling_x()).unwrap();
        called.table.connect(rows).unwrap();
        let specs = called.output_pin_specs();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name, "twice");
        assert_eq!(specs[0].pin_type, DataType::NUMBER_BUFFER.into());
        let twice = graph.add_node(called).output_pin().unwrap();
        graph.set_output(twice);

        let executable = crate::test_utils::compile_blocking(Box::new(graph)).unwrap();
        let calls_per_row = executable
            .entry_function()
            .code
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::ForEachRow(_)))
            .count();
        assert_eq!(calls_per_row, 1);
    }

    /// A row with no member for what the function takes cannot call it.
    #[test]
    fn a_function_reading_a_member_the_rows_lack_is_refused() {
        let table = Table::new(vec![column("y", ValueType::Number)], vec![]).unwrap();
        let refused = HirCallOnEachRow::new(table, &doubling_x());
        assert_eq!(refused.unwrap_err().kind(), utils::ErrorKind::User);
    }
}
