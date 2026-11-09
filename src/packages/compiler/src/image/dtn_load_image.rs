use crate::data_graph::{DataGraph, DataNode, TypedDataNode};
use crate::ir::{
    DtnConstant, DtnDecodeImage, DtnFlatColorImage, DtnLoadFile, DtnMatchOption, IrGraph,
};
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use runtime::operations::prelude::{DataType, DtyBytes, DtyImage, DtyPath};
use utils::{ImageSize, Result};
use values::prelude::{ColorValue, ImageSizeValue};

/// Loads an image from disk: reads the file, then decodes it. With no file
/// picked yet, a transparent image: an empty value, not a degraded one.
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
            Box::new(transparent_pixel()),
        );
        image.label = self.label;
        image.option.connect(file)?;
        graph.add_node(image).try_typed()
    }
}

/// One transparent pixel, transparent wherever it is sampled or fitted. Not
/// of the render size: the match folds what its cases read into its key, so
/// the image and everything reading it would be keyed anew on every resize,
/// and could not be warmed at load.
fn transparent_pixel() -> DataGraph {
    let mut graph = DataGraph::new();
    let mut pixel = DtnFlatColorImage::new();
    pixel
        .color
        .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
    pixel
        .size
        .connect(graph.add_node(DtnConstant::new(ImageSizeValue(ImageSize::ONE_PIXEL))));
    let pixel = graph.add_node(pixel);
    graph.set_output(pixel);
    graph
}
