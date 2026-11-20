//! `DtnResizeImage` targeting a *constant* `ImageSize` pin rather than the render
//! size. The root's fit then upscales that small image back up, so the
//! result is visibly blocky where `resize_image` is not - which is the point:
//! the target size is an ordinary pin, not secretly the render size.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::operations::prelude::*;
use slots::prelude::*;
use utils::ImageSize;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let source = path_input(&mut graph, "source", SOURCE_HORIZONTAL);
    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image.label = Some("test pattern".into());
        load_image.path.connect(source);
        graph.add_node(load_image)
    };

    let placement = graph.add_parameter_with_metadata::<DtyResizePlacement>(
        "placement",
        ValueWithMetadata::from(ResizePlacement::Fit).into_parts().1,
    );
    let filter = graph.add_parameter_with_metadata::<DtyInterpolationFilter>(
        "filter",
        ValueWithMetadata::from(InterpolationFilter::Nearest)
            .into_parts()
            .1,
    );
    let target_size = graph.add_node(DtnConstant::new(ImageSizeValue(ImageSize::new(32, 24)?)));

    let resize_image = {
        let mut resize = DtnResizeImage::new();
        resize.image.connect(load_image);
        resize.placement.connect(placement);
        resize.filter.connect(filter);
        resize.target_size.connect(target_size);
        graph.add_node(resize)
    };

    graph.set_output(resize_image);
    Ok(Box::new(graph))
}

/// An input of the test's root, a path at `path` unless a variant gives
/// another.
fn path_input(graph: &mut DataGraph, name: &str, path: &str) -> OutputPin<DtyPath> {
    graph.add_parameter_with_metadata(
        name,
        ValueMetadata::Path(PathMetadata {
            default: path.into(),
        }),
    )
}

/// Relative to the crate root, which the runner pins as the working directory -
/// the config overrides `source` by relative path the same way.
const SOURCE_HORIZONTAL: &str = "test-images/test_pattern_horizontal.png";
