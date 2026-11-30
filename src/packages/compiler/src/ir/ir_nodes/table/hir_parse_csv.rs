use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::Table;
use utils::{OptionExt, Result, ResultExt};

/// Parses a CSV file's bytes (`OpParseCsv`) and outputs the Table, a Bundle
/// of one column per schema entry (lowered to one operand per column).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirParseCsv {
    pub label: Option<String>,
    pub bytes: InputPin<DtyBytes>,
    /// What it outputs: a Table of columns alone.
    table: Table,
    /// How each column of `table` is parsed, in its order.
    schema: Vec<CsvColumn>,
}

impl HirParseCsv {
    /// Errs on a member of `table` that is not a column, or a column of a
    /// ValueType a CSV can't hold yet (`LeafType::column_encoding`).
    pub fn new(table: Table) -> Result<Self> {
        let schema = csv_schema(&table)?;
        Ok(hir_parse_csv_with_pins!({ label: None, table, schema }))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // Each column in the encoding it is parsed into (`LeafType::column_encoding`).
        vec![
            OutputPinSpec::new("output", self.pin_type()).with_part_produces(|column| {
                column
                    .column_encoding()
                    .map_or(slots::Produces::AtRuntime, slots::Produces::Fixed)
            }),
        ]
    }

    /// What `csv_header` writes the header of.
    pub fn schema(&self) -> &[CsvColumn] {
        &self.schema
    }
}

fn csv_schema(table: &Table) -> Result<Vec<CsvColumn>> {
    table
        .members()
        .iter()
        .map(|member| {
            let column = member.slot_type.column_type().with_internal_context(|| {
                format!(
                    "`{}`, a member of a Table read from a CSV, is not a column",
                    member.id
                )
            })?;
            Ok(CsvColumn {
                id: member.id.clone(),
                encoding: column
                    .column_encoding()
                    .with_context(|| format!("in the column `{}`", member.id))?,
            })
        })
        .collect()
}

impl DynOutputNode for HirParseCsv {
    fn pin_type(&self) -> PinType {
        DataType::Slot(self.table.slot_type()).into()
    }
}

impl TypedHirNode for HirParseCsv {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirParseCsv {
    fn into_node(self) -> IrNode {
        IrNode::ParseCsv(Box::new(self))
    }
}
