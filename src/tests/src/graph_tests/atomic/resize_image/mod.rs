//! `DtnResizeImage` targeting the render size, across the placement x filter
//! matrix (the config gives all three of `source`, `placement` and `filter` as
//! the root's inputs). Each variant shows the test pattern fitted/filled/stretched into the
//! render size with the chosen interpolation.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::operations::prelude::*;
use slots::EditingSpec;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let source = path_input(&mut graph, "source", SOURCE_HORIZONTAL);
    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image.label = Some("test pattern".into());
        load_image.path.connect(source);
        graph.add_node(load_image)
    };

    let placement = graph.add_parameter_with_default::<DtyResizePlacement>(
        "placement",
        ResizePlacement::Fit.to_value(),
        ResizePlacement::editing_spec(),
    );
    let filter = graph.add_parameter_with_default::<DtyInterpolationFilter>(
        "filter",
        InterpolationFilter::Linear.to_value(),
        InterpolationFilter::editing_spec(),
    );

    let resize_image = {
        let mut resize = DtnResizeImage::new();
        resize.image.connect(load_image);
        resize.placement.connect(placement);
        resize.filter.connect(filter);
        resize.target_size.connect(graph.render_size());
        graph.add_node(resize)
    };

    graph.set_output(resize_image);
    Ok(Box::new(graph))
}

/// An input of the test's root, a path at `path` unless a variant gives
/// another.
fn path_input(graph: &mut DataGraph, name: &str, path: &str) -> OutputPin<DtyPath> {
    graph.add_parameter_with_default(
        name,
        Value::Path(PathValue::new(path)),
        EditingSpec::default(),
    )
}

/// Relative to the crate root, which the runner pins as the working directory -
/// the config overrides `source` by relative path the same way.
const SOURCE_HORIZONTAL: &str = "test-images/test_pattern_horizontal.png";
