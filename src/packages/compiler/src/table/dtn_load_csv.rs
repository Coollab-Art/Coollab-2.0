use crate::data_graph::{DataGraph, DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{DtnEmbeddedFile, DtnLoadFile, DtnParseCsv, IrGraph};
use crate::load_file::load_and_decode_dyn;
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::csv_header;
use runtime::operations::prelude::{DataType, DtyPath};
use slots::Table;
use std::sync::Arc;
use utils::Result;

/// Loads a Table of the columns `table` declares from a CSV file: reads the
/// file, then parses it (`DtnParseCsv`). With no file picked yet, a Table
/// with no row.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnLoadCsv {
    pub label: Option<String>,
    /// See `DtnLoadFile::content_hash`: without it, a change to the file is
    /// read again with no recompile.
    pub content_hash: Option<u64>,
    pub path: InputPin<DtyPath>,
    /// What parses the file once read, its `bytes` not yet connected.
    parse: DtnParseCsv,
}

impl DtnLoadCsv {
    /// Errs as `DtnParseCsv::new` does.
    pub fn new(table: Table) -> Result<Self> {
        Ok(dtn_load_csv_with_pins!({
            label: None,
            content_hash: None,
            parse: DtnParseCsv::new(table)?,
        }))
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for DtnLoadCsv {
    fn data_type(&self) -> DataType {
        self.parse.data_type()
    }
}

impl TypedDataNode for DtnLoadCsv {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut file = DtnLoadFile::new();
        file.content_hash = self.content_hash;
        file.path.connect(self.path.require_producer()?);
        let mut parse = self.parse;
        parse.label = self.label.clone();
        let no_row = {
            let header = csv_header(parse.schema())?;
            let mut graph = DataGraph::new();
            let mut parse = parse.clone();
            parse
                .bytes
                .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(header.into_bytes()))));
            let table = graph.add_node(parse);
            graph.set_output(table);
            graph
        };
        let data_type = parse.data_type();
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
    use crate::ir::DtnConstant;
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
        let path = graph.add_node(DtnConstant::new(PathValue::new("words.csv")));
        let mut load = DtnLoadCsv::new(table).unwrap();
        load.path.connect(path);
        let load = graph.add_node(load).unwrap();
        graph.set_output(load);

        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        assert_eq!(function.code.outputs.len(), 3);
    }
}
