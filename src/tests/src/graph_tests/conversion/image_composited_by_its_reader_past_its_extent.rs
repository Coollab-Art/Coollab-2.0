//! `test_pattern_vertical.png`, tall, transparent outside its extent, stored as opaque colours by
//! a reader declaring its alpha composited over white (`HirConvertImage`'s losses, no wire's
//! conversion), then read as a function where each pixel of the wide render lies: opaque
//! everywhere, and white on the sides, past the file's extent, where the backdrop shows.

use super::converted_image_is_opaque_past_its_extent::{
    set_pixels_read_as_a_function, transparent_outside_pattern, verify_opaque_past_the_extent,
};
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;
use compiler::ir::*;
use slots::prelude::ImageStorageValue;
use slots::{AlphaEncoding, AlphaRemoval, Backdrop, Encoding, Format, LeafType, Stored};

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let pattern = transparent_outside_pattern(&mut graph)?;
    let composited = {
        let mut composited = HirConvertImage::new();
        composited.image.connect(pattern)?;
        composited
            .target
            .connect(
                graph.add_node(HirConstant::new(ImageStorageValue(Stored::new(
                    Encoding::linear_color(AlphaEncoding::Opaque),
                    Format::F16,
                )?))),
            );
        composited.losses.alpha = AlphaRemoval::CompositeOver(Backdrop::new([1.; 3]));
        composited.output_type = LeafType::IMAGE;
        graph.add_node(composited)
    };
    set_pixels_read_as_a_function(&mut graph, composited)?;
    Ok(Box::new(graph))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_opaque_past_the_extent(run, [1.; 3])
}
