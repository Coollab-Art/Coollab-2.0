use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{DtnDecodeImage, DtnLoadFile, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use runtime::operations::prelude::{DataType, DtyImage, DtyPath};
use utils::Result;

/// Loads an image from disk: reads the file, then decodes it. Hot-reloads on
/// disk changes when `is_hot_reloaded` is set.
#[derive(Debug, Clone, DataNode)]
pub struct DtnLoadImage {
    pub label: Option<String>,
    pub is_hot_reloaded: bool,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadImage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", DataType::Image)]
    }
}

impl TypedDataNode for DtnLoadImage {
    type Outputs = Result<OutputPin<DtyImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let path = self
            .path
            .producer()
            .ok_or("the 'path' pin is unplugged - connect it before expand_into")?;
        let file = {
            let mut file = DtnLoadFile::new();
            file.is_hot_reloaded = self.is_hot_reloaded;
            file.path.connect(path);
            graph.add_node(file)
        };
        let mut decode = DtnDecodeImage::new();
        decode.label = self.label;
        decode.data.connect(file);
        Ok(graph.add_node(decode))
    }
}
