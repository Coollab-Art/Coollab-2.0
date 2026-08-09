use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::*;
use utils::ImageSize;
use values::prelude::*;
use variables::prelude::*;

// Resizes to a fixed, small resolution (fed by a constant `ImageSize` pin) rather
// than the render size, so the output boundary then upscales a low-res image -
// a visibly distinct result from `resize_image` (which targets the render size).
const SOURCE_HORIZONTAL: &str = "test-images/test_pattern_horizontal.png";

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let source = graph.add_node(DtnVariable::<DtyPath>::new(
        VariableId("source".to_owned()),
        NamedVariable {
            name: "source".to_owned(),
            value: ValueWithMetadata::Path(
                PathValue::new(SOURCE_HORIZONTAL),
                PathMetadata::default(),
            ),
        },
    ));
    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image.label = Some("test pattern".to_owned());
        load_image.path.connect(source);
        graph.add_node(load_image)
    };

    let placement = graph.add_node(DtnVariable::<DtyResizePlacement>::new(
        VariableId("placement".to_owned()),
        NamedVariable {
            name: "placement".to_owned(),
            value: ResizePlacement::Fit.into(),
        },
    ));
    let filter = graph.add_node(DtnVariable::<DtyInterpolationFilter>::new(
        VariableId("filter".to_owned()),
        NamedVariable {
            name: "filter".to_owned(),
            value: InterpolationFilter::Nearest.into(),
        },
    ));
    let target_size = graph.add_node(DtnConstant::new(ImageSizeValue(ImageSize {
        width: 32,
        height: 24,
    })));
    let resize = {
        let mut resize = DtnResizeImage::new();
        resize.image.connect(load_image);
        resize.placement.connect(placement);
        resize.filter.connect(filter);
        resize.target_size.connect(target_size);
        graph.add_node(resize)
    };
    graph.set_output(resize);
    Ok(Box::new(graph))
}
