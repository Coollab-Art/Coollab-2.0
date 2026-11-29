//! `HirAddedImages`: a grey added onto the test pattern shrunk to half the render size. The
//! pattern shows, lightened by the grey, over the top-left quarter, where its pixels are; past its
//! edges, its last row and column stretch to the grey's size (`b` clamped at its edge). Where the
//! pattern is white, the sum passes 1, which the PNG saturates.

use crate::Result;
use compiler::hir_graph::*;
use compiler::image::{HirAddedImages, HirLoadImage, flat_color_image};
use compiler::ir::*;
use runtime::operations::prelude::*;
use slots::prelude::*;
use utils::ImageSize;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let render_size = graph.render_size();
    let grey = flat_color_image(
        &mut graph,
        render_size,
        ColorValue::new(0.25, 0.25, 0.25, 1.0),
    );
    let pattern = {
        let mut load_image = HirLoadImage::new();
        load_image
            .path
            .connect(graph.add_node(HirConstant::new(PathValue::new(SOURCE))));
        graph.add_node(load_image)
    };
    let shrunk = {
        let mut resize = HirResizeImage::new(pattern)?;
        resize
            .placement
            .connect(graph.add_node(HirConstant::new(ResizePlacement::Stretch)));
        resize
            .filter
            .connect(graph.add_node(HirConstant::new(InterpolationFilter::Linear)));
        resize
            .target_size
            .connect(graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new(64, 48)?))));
        graph.add_node(resize)
    };
    let added_images = {
        let mut added = HirAddedImages::new();
        added.a.connect(grey);
        added.b.connect(shrunk)?;
        graph.add_node(added)
    };

    graph.set_output(added_images);
    Ok(Box::new(graph))
}

const SOURCE: &str = "test-images/test_pattern_horizontal.png";
