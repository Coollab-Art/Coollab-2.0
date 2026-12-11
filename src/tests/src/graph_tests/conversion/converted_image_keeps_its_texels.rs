//! A 5x3 PNG converted on its wire into an input storing opaque colours (its alpha composited
//! over black) is baked at its own resolution over its own span: each texel of the conversion is
//! one of the file's, never resampled at the render size. The file spans more than the frame of
//! its size, so a bake over that frame, or at another resolution, would sample it between its
//! texels: the colours tell (`table/image_pixels_within_their_span` checks where each pixel lies).

use crate::run_tests::CheckRun;
use crate::{Result, verify};
use compiler::convert;
use compiler::hir_graph::*;
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::*;
use compiler::pin::PinType;
use runtime::operations::prelude::{DataType, Outside};
use slots::prelude::{NumberValue, Value};
use slots::{
    AlphaEncoding, AlphaRemoval, Backdrop, ElementRole, Encoding, Form, Format, LeafType,
    ResolvedConversion, SlotType, Stored, ValueType,
};
use std::sync::Arc;

const WIDTH: usize = 5;
const HEIGHT: usize = 3;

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
        // Spanning more than the frame of its size, so a bake over that frame would sample it
        // between its texels.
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
    let opaque = DataType::Slot(SlotType::Leaf(LeafType::of(
        ValueType::Color,
        Form::FUNCTION_OF_A_POSITION_2D,
    )));
    let converted = convert(
        &mut graph,
        file,
        &PinType::Data(opaque),
        ResolvedConversion {
            alpha: Some(AlphaRemoval::CompositeOver(Backdrop::BLACK)),
            ..ResolvedConversion::default()
        },
        |_| Stored::new(Encoding::linear_color(AlphaEncoding::Opaque), Format::F16),
    )?;
    let pixels = {
        let mut pixels = HirImagePixels::new()?;
        pixels.image.connect(converted)?;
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
    let colors = outputs.column(ElementRole::Color.slot_id().as_str())?;
    let count = colors.known_len()?;
    verify!(
        count == WIDTH * HEIGHT,
        "{count} pixels, expected the file's {}",
        WIDTH * HEIGHT
    );
    // The file's texels, as `texels_5x3.png` was written, in reading order: an sRGB colour, as a
    // colour value holds it.
    for (index, color) in colors.element_values()?.iter().enumerate() {
        let (x, y) = (index % WIDTH, index / WIDTH);
        let expected = [
            (x * 60) as f64 / 255.,
            (y * 120) as f64 / 255.,
            if (x + y) % 2 == 1 { 1. } else { 0. },
        ];
        let Value::Color(got) = color else {
            panic!("the pixel ({x}, {y}) is a {color:?}, no colour");
        };
        let got = [got.r, got.g, got.b].map(f64::from);
        let off = (got.iter().zip(expected)).any(|(got, expected)| (got - expected).abs() > 0.01);
        verify!(
            !off,
            "the pixel ({x}, {y}) is {got:?}, the file's is {expected:?}"
        );
    }
    Ok(())
}
