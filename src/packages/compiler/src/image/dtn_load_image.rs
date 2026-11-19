use crate::data_graph::{DataGraph, DataNode, TypedDataNode};
use crate::ir::{
    DtnConstant, DtnConstantDyn, DtnDecodeImage, DtnFlatColorImage, DtnFlatImage, DtnLoadFile,
    IrGraph,
};
use crate::load_file::load_and_decode;
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use runtime::operations::prelude::{DataType, DtyImage, DtyPath, FileDepth, FilePixels};
use slots::prelude::{
    ColorValue, Direction3DValue, ImageSizeValue, NormalizedValue, Value, Vector4Value,
};
use utils::{ImageSize, Result};

/// Loads an image from disk: reads the file, then decodes it. With no file
/// picked yet, a transparent image - or for pixels that are not a colour, one
/// storing zeros: an empty value, not a degraded one.
#[derive(Debug, Clone, DataNode)]
pub struct DtnLoadImage {
    pub label: Option<String>,
    pub is_hot_reloaded: bool,
    /// See `DtnLoadFile::content_hash`.
    pub content_hash: Option<u64>,
    /// What the file's pixels are: a colour unless its reader knows better.
    pub pixels: FilePixels,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadImage {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", DataType::IMAGE)]
    }
}

impl TypedDataNode for DtnLoadImage {
    type Outputs = Result<OutputPin<DtyImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut file = DtnLoadFile::new();
        file.is_hot_reloaded = self.is_hot_reloaded;
        file.content_hash = self.content_hash;
        file.path.connect(self.path.require_producer()?);
        let pixels = self.pixels;
        load_and_decode(
            graph,
            file,
            self.label.clone(),
            |graph, bytes| {
                let mut decode = DtnDecodeImage::new();
                decode.label = self.label;
                decode.pixels = pixels;
                decode.data.connect(bytes);
                graph.add_node(decode)
            },
            Box::new(empty_pixel(pixels)?),
        )
    }
}

/// One empty pixel of `pixels`, which wherever it is sampled or fitted reads
/// as nothing: transparent, or zeros. Not of the render size: the match
/// folds what its cases read into its key, so the image and everything
/// reading it would be keyed anew on every resize, and could not be warmed
/// at load.
fn empty_pixel(pixels: FilePixels) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let size = graph.add_node(DtnConstant::new(ImageSizeValue(ImageSize::ONE_PIXEL)));
    let zeros = match pixels {
        FilePixels::Color => {
            let mut pixel = DtnFlatColorImage::new();
            pixel
                .color
                .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
            pixel.size.connect(size);
            let pixel = graph.add_node(pixel);
            graph.set_output(pixel);
            return Ok(graph);
        }
        FilePixels::MappedDirections(_) => Value::Direction3D(Direction3DValue(glam::DVec3::ZERO)),
        FilePixels::Normalized => Value::Normalized(NormalizedValue(0.)),
        FilePixels::Vector4 => Value::Vector4(Vector4Value(glam::DVec4::ZERO)),
    };
    let mut pixel = DtnFlatImage::new(pixels.encoding(FileDepth::Bits8))?;
    pixel
        .value
        .connect(graph.add_node(DtnConstantDyn::new(zeros)))?;
    pixel.size.connect(size);
    let pixel = graph.add_node(pixel);
    graph.set_output(pixel);
    Ok(graph)
}
