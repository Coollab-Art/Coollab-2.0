use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::csv_cell_encoding;
use runtime::operations::prelude::*;
use slots::{Bundle, Shape, SlotType};
use utils::{Result, ResultExt, internal_error};

/// Parses a CSV file's bytes into a Table of the columns its schema says
/// (`OpParseCsv`): one output per column, in order.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnParseCsv {
    pub label: Option<String>,
    pub bytes: InputPin<DtyBytes>,
    /// What it outputs: a Table of columns alone.
    table: Bundle,
}

impl DtnParseCsv {
    /// Errs on a member of `table` that is not a column, or a column of a
    /// kind a CSV can't hold yet (`csv_cell_encoding`).
    pub fn new(table: Bundle) -> Result<Self> {
        csv_schema(&table)?;
        Ok(dtn_parse_csv_with_pins!({ label: None, table }))
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }

    /// The columns the op parses: one per member of its Table.
    pub(crate) fn schema(&self) -> Result<Vec<CsvColumn>> {
        csv_schema(&self.table)
    }
}

fn csv_schema(table: &Bundle) -> Result<Vec<CsvColumn>> {
    table
        .members()
        .iter()
        .map(|member| {
            let kind = member
                .slot_type
                .as_simple()
                .filter(|simple| simple.shape() == Shape::Buffer)
                .map(|simple| *simple.kind())
                .ok_or_else(|| {
                    internal_error!(
                        "`{}`, a member of a Table read from a CSV, is not a column",
                        member.id
                    )
                })?;
            Ok(CsvColumn {
                id: member.id.clone(),
                encoding: csv_cell_encoding(kind)
                    .with_context(|| format!("in the column `{}`", member.id))?,
            })
        })
        .collect()
}

impl DynOutputNode for DtnParseCsv {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.table.clone()))
    }
}

impl TypedDataNode for DtnParseCsv {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnParseCsv {
    fn into_node(self) -> IrNode {
        IrNode::ParseCsv(Box::new(self))
    }
}
