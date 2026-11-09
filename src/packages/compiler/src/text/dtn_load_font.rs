use crate::data_graph::{DataGraph, DataNode, TypedDataNode};
use crate::ir::{DtnDefaultFont, DtnLoadFile, DtnMatchOption, DtnParseFont, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use runtime::operations::prelude::{DataType, DtyBytes, DtyFontSystem, DtyPath};
use utils::Result;

/// Loads a font from disk: reads the file, then parses it. With no file
/// picked yet, the default font.
#[derive(Debug, Clone, DataNode)]
pub struct DtnLoadFont {
    pub label: Option<String>,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadFont {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", DataType::FontSystem)]
    }
}

impl TypedDataNode for DtnLoadFont {
    type Outputs = Result<OutputPin<DtyFontSystem>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let file = {
            let mut file = DtnLoadFile::new();
            // TODO(DtnText) hot reload toggle for fonts?
            file.is_hot_reloaded = false;
            file.path.connect(self.path.require_producer()?);
            graph.add_node(file)
        };
        let mut font = DtnMatchOption::new::<DtyBytes, DtyFontSystem>(
            Box::new(DataGraph::of_one_input::<DtyBytes, _>(
                "bytes",
                |graph, bytes| {
                    let mut font = DtnParseFont::new();
                    font.label = self.label.clone();
                    font.data.connect(bytes);
                    graph.add_node(font)
                },
            )),
            Box::new(DtnDefaultFont::new()),
        );
        font.label = self.label;
        font.option.connect(file)?;
        graph.add_node(font).try_typed()
    }
}
