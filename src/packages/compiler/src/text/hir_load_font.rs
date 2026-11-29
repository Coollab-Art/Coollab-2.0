use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{HirDefaultFont, HirLoadFile, HirParseFont, IrGraph};
use crate::load_file::load_and_decode;
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use runtime::operations::prelude::{DataType, DtyFontSystem, DtyPath};
use utils::Result;

/// Loads a font from disk: reads the file, then parses it. With no file
/// picked yet, the default font.
#[derive(Debug, Clone, HirNode)]
pub struct HirLoadFont {
    pub label: Option<String>,
    pub path: InputPin<DtyPath>,
}

impl HirLoadFont {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", DataType::FONT_SYSTEM)]
    }
}

impl TypedHirNode for HirLoadFont {
    type Outputs = Result<OutputPin<DtyFontSystem>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut file = HirLoadFile::new();
        // TODO(HirText) hot reload toggle for fonts?
        file.is_hot_reloaded = false;
        file.path.connect(self.path.require_producer()?);
        load_and_decode(
            graph,
            file,
            self.label.clone(),
            |graph, bytes| {
                let mut font = HirParseFont::new();
                font.label = self.label;
                font.data.connect(bytes);
                graph.add_node(font)
            },
            Box::new(HirDefaultFont::new()),
        )
    }
}
