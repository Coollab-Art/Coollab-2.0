use crate::hir_graph::{DynOutputNode, HirGraph, HirNode, TypedHirNode};
use crate::ir::{HirEmbeddedFile, HirLoadFile, HirParseCsv, IrGraph};
use crate::load_file::load_and_decode_dyn;
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use runtime::operations::csv_header;
use runtime::operations::prelude::DtyPath;
use slots::Table;
use std::sync::Arc;
use utils::Result;

/// Loads a Table of the columns `table` declares from a CSV file: reads the
/// file, then parses it (`HirParseCsv`). With no file picked yet, a Table
/// with no row.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirLoadCsv {
    pub label: Option<String>,
    /// See `HirLoadFile::content_hash`: without it, a change to the file is
    /// read again with no recompile.
    pub content_hash: Option<u64>,
    pub path: InputPin<DtyPath>,
    /// What parses the file once read, its `bytes` not yet connected.
    parse: HirParseCsv,
}

impl HirLoadCsv {
    /// Errs as `HirParseCsv::new` does.
    pub fn new(table: Table) -> Result<Self> {
        Ok(hir_load_csv_with_pins!({
            label: None,
            content_hash: None,
            parse: HirParseCsv::new(table)?,
        }))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.pin_type())]
    }
}

impl DynOutputNode for HirLoadCsv {
    fn pin_type(&self) -> PinType {
        self.parse.pin_type()
    }
}

impl TypedHirNode for HirLoadCsv {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut file = HirLoadFile::new();
        file.content_hash = self.content_hash;
        file.path.connect(self.path.require_producer()?);
        let mut parse = self.parse;
        parse.label = self.label.clone();
        let no_row = {
            let header = csv_header(parse.schema())?;
            let mut graph = HirGraph::new();
            let mut parse = parse.clone();
            parse
                .bytes
                .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(header.into_bytes()))));
            let table = graph.add_node(parse);
            graph.set_output(table);
            graph
        };
        let data_type = parse.pin_type().into_data_type()?;
        load_and_decode_dyn(
            graph,
            file,
            self.label,
            data_type,
            |graph, bytes| {
                parse.bytes.connect(bytes);
                graph.add_node(parse)
            },
            Box::new(no_row),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::HirConstant;
    use crate::table::test_helpers::column;
    use crate::test_utils::codegen_blocking;
    use slots::ValueType;
    use slots::prelude::PathValue;

    /// The load and both of its cases (the file's rows, no row while no
    /// file is picked) wire up: one output per column, a column of texts
    /// among them.
    #[test]
    fn a_table_loaded_from_a_csv_codegens_to_one_output_per_column() {
        let table = Table::new(
            vec![
                column("weight", ValueType::Number),
                column("count", ValueType::Integer),
                column("word", ValueType::Text),
            ],
            vec![],
        )
        .unwrap();
        let mut graph = IrGraph::new();
        let path = graph.add_node(HirConstant::new(PathValue::new("words.csv")));
        let mut load = HirLoadCsv::new(table).unwrap();
        load.path.connect(path);
        let load = graph.add_node(load).unwrap();
        graph.set_output(load);

        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        assert_eq!(function.code.outputs.len(), 3);
    }
}
