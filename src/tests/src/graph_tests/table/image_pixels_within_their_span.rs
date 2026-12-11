//! `HirImagePixels` on `texels_5x3.png` spanning more than the frame of its size - that frame grown
//! by 1 on every side, from (-8/3, -2) to (8/3, 2) - places each pixel at its centre within that
//! span, where a function reading the image finds it: never as if the image spanned the frame of
//! its size.

use crate::run_tests::CheckRun;
use crate::{Result, verify};
use compiler::hir_graph::*;
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::*;
use runtime::operations::prelude::{DataType, Outside};
use slots::ElementRole;
use slots::prelude::{NumberValue, Value};
use std::sync::Arc;

const WIDTH: usize = 5;
const HEIGHT: usize = 3;
/// The corners of the span: the frame of a 5x3 image, from (-5/3, -1) to (5/3, 1), grown by 1.
const MIN: [f64; 2] = [-8. / 3., -2.];
const MAX: [f64; 2] = [8. / 3., 2.];

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let file = {
        let mut decode = HirDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
                include_bytes!("../../../test-images/texels_5x3.png").to_vec(),
            ))));
        let decoded = graph.add_node(decode);
        let region = {
            let mut region = HirBakeRegion::new();
            region
                .frame_size
                .connect(graph.add_node(HirImageSize::new(decoded.clone())));
            region.add_dilation(graph.add_node(HirConstant::new(NumberValue(1.))));
            graph.add_node_with_outputs(region)
        };
        let mut spanned = HirSetImageSpan::new(DataType::COLOR_IMAGE);
        spanned.image.connect(decoded)?;
        spanned
            .outside
            .connect(graph.add_node(HirConstant::new(Outside::Transparent)));
        spanned.set_region(region.region);
        graph.add_node(spanned)
    };
    let pixels = {
        let mut pixels = HirImagePixels::new()?;
        pixels.image.connect(file)?;
        pixels
            .keep_by
            .connect(graph.add_node(HirConstant::new(KeepPixelsBy::All)));
        pixels
            .threshold
            .connect(graph.add_node(HirConstant::new(HirImagePixels::DEFAULT_THRESHOLD)));
        pixels
            .stride
            .connect(graph.add_node(HirConstant::new(HirImagePixels::DEFAULT_STRIDE)));
        graph.add_node(pixels)
    };
    let read = graph.add_node(HirReadBack::of(pixels)?);
    graph.set_output(read);
    Ok(Box::new(graph))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    let outputs = run.advance_to(0)?;
    let positions = outputs.column(ElementRole::Position.slot_id().as_str())?;
    let count = positions.known_len()?;
    verify!(
        count == WIDTH * HEIGHT,
        "{count} pixels, expected the file's {}",
        WIDTH * HEIGHT
    );
    for (index, position) in positions.element_values()?.iter().enumerate() {
        let (x, y) = (index % WIDTH, index / WIDTH);
        // The texel's centre, its uv from the top-left corner, `y` down; the span's `y` up.
        let uv = [
            (x as f64 + 0.5) / WIDTH as f64,
            (y as f64 + 0.5) / HEIGHT as f64,
        ];
        let expected = [
            MIN[0] + uv[0] * (MAX[0] - MIN[0]),
            MAX[1] - uv[1] * (MAX[1] - MIN[1]),
        ];
        let Value::Vector2(got) = position else {
            panic!("the pixel ({x}, {y}) is at a {position:?}, no 2D vector");
        };
        let got = [got.0.x, got.0.y];
        let off = (got.iter().zip(expected)).any(|(got, expected)| (got - expected).abs() > 1e-4);
        verify!(
            !off,
            "the pixel ({x}, {y}) is at {got:?}, its centre in the span is at {expected:?}"
        );
    }
    Ok(())
}
