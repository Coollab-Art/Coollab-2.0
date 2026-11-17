use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{DtnDefaultFont, DtnLoadFile, DtnParseFont, IrGraph};
use crate::load_file::load_and_decode;
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use runtime::operations::prelude::{DataType, DtyFontSystem, DtyPath};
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
        vec![OutputPinSpec::new("output", DataType::FONT_SYSTEM)]
    }
}

impl TypedDataNode for DtnLoadFont {
    type Outputs = Result<OutputPin<DtyFontSystem>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut file = DtnLoadFile::new();
        // TODO(DtnText) hot reload toggle for fonts?
        file.is_hot_reloaded = false;
        file.path.connect(self.path.require_producer()?);
        Ok(load_and_decode(
            graph,
            file,
            self.label.clone(),
            |graph, bytes| {
                let mut font = DtnParseFont::new();
                font.label = self.label;
                font.data.connect(bytes);
                graph.add_node(font)
            },
            Box::new(DtnDefaultFont::new()),
        ))
    }
}
