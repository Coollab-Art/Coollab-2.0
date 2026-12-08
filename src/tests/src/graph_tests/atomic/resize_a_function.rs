//! `HirResizeImage` given a procedural function - an orange disk of radius 0.5 of half the
//! image's height, a function of a position - which is baked straight at its 32x24 target size,
//! never at the render size then resampled: the root's fit upscales those 32x24 texels, so the
//! disk's hard edge is spread over one texel, a few pixels wide. A sharp edge would show the bake
//! taken at the render size.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::{CodeEnvironment, SharedModuleResolver};
use runtime::operations::prelude::*;
use slots::prelude::*;
use slots::{AlphaEncoding, Encoding, Form};
use utils::ImageSize;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let disk = graph.add_node(HirValueFunction::new(
        "fn main(position: vec2f) -> vec4f { return select(vec4f(0.0), vec4f(1.0, 0.5, 0.0, 1.0), length(position) < 0.5); }",
        "main",
        ValueFunctionType {
            encoding: Encoding::linear_color(AlphaEncoding::Premultiplied).into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        },
        vec![],
        CodeEnvironment::new(SharedModuleResolver::none(), None),
    )?);
    let resized = {
        let mut resize = HirResizeImage::new(disk)?;
        resize
            .placement
            .connect(graph.add_node(HirConstant::new(ResizePlacement::Fit)));
        resize
            .filter
            .connect(graph.add_node(HirConstant::new(InterpolationFilter::Nearest)));
        resize
            .target_size
            .connect(graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new(32, 24)?))));
        graph.add_node(resize)
    };
    graph.set_output(resized);
    Ok(Box::new(graph))
}
