use crate::data_graph::{DataGraph, DataNode, TypedDataNode};
use crate::image::flat_color_initial;
use crate::ir::{DtnDecodeImage, DtnLoadFile, DtnMatchOption, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use runtime::operations::NoneWarning;
use runtime::operations::prelude::{DataType, DtyBytes, DtyImage, DtyPath};
use utils::Result;
use values::prelude::ColorValue;

/// Loads an image from disk: reads the file, then decodes it. With no file
/// picked yet, a transparent image, and a warning saying so.
#[derive(Debug, Clone, DataNode)]
pub struct DtnLoadImage {
    pub label: Option<String>,
    pub is_hot_reloaded: bool,
    /// See `DtnLoadFile::content_hash`.
    pub content_hash: Option<u64>,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadImage {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", DataType::Image)]
    }
}

impl TypedDataNode for DtnLoadImage {
    type Outputs = Result<OutputPin<DtyImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let path = self.path.require_producer()?;
        let file = {
            let mut file = DtnLoadFile::new();
            file.is_hot_reloaded = self.is_hot_reloaded;
            file.content_hash = self.content_hash;
            file.path.connect(path);
            graph.add_node(file)
        };
        let mut image = DtnMatchOption::new::<DtyBytes, DtyImage>(
            Box::new(DataGraph::of_one_input::<DtyBytes, _>(
                "bytes",
                |graph, bytes| {
                    let mut decode = DtnDecodeImage::new();
                    decode.label = self.label.clone();
                    decode.data.connect(bytes);
                    graph.add_node(decode)
                },
            )),
            Box::new(flat_color_initial(ColorValue::new(0., 0., 0., 0.))),
        );
        image.label = self.label;
        image.none_warning = Some(NoneWarning {
            headline: "No image file is picked".to_owned(),
            fix: "pick an image file".to_owned(),
        });
        image.option.connect(file)?;
        graph.add_node(image).try_typed()
    }
}
