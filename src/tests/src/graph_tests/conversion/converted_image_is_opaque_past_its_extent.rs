//! `test_pattern_vertical.png`, tall, transparent outside its extent, converted on its wire into an
//! input storing opaque colours (its alpha composited over black), then read as a function where
//! each pixel of the wide render lies: opaque everywhere, and black on the sides, past the file's
//! extent. The conversion composites what the image is outside it too: a transparent outside kept
//! as it is would leave the sides transparent, where nothing asked for any alpha.

use crate::run_tests::CheckRun;
use crate::{Result, verify};
use compiler::convert;
use compiler::hir_graph::*;
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::*;
use compiler::pin::{OutputPin, PinType, TypedAtConstruction};
use compiler::{CodeEnvironment, SharedModuleResolver};
use runtime::operations::prelude::{DataType, Outside};
use slots::prelude::Value;
use slots::{
    AlphaEncoding, AlphaRemoval, Backdrop, ElementRole, Encoding, Form, Format, InputKind,
    LeafType, ResolvedConversion, SlotId, SlotType, Stored, ValueType,
};
use std::sync::Arc;

/// Half the width of the file, 720x1280, in the frame its height spans: past it, its outside.
const HALF_WIDTH: f64 = 720. / 1280.;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let pattern = transparent_outside_pattern(&mut graph)?;
    let opaque = DataType::Slot(SlotType::Leaf(LeafType::of(
        ValueType::Color,
        Form::FUNCTION_OF_A_POSITION_2D,
    )));
    let converted = convert(
        &mut graph,
        pattern,
        &PinType::Data(opaque),
        ResolvedConversion {
            alpha: Some(AlphaRemoval::CompositeOver(Backdrop::BLACK)),
            ..ResolvedConversion::default()
        },
        |_| Stored::new(Encoding::linear_color(AlphaEncoding::Opaque), Format::F16),
    )?;
    set_pixels_read_as_a_function(&mut graph, converted)?;
    Ok(Box::new(graph))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_opaque_past_the_extent(run, [0.; 3])
}

/// `test_pattern_vertical.png`, transparent outside its extent.
pub(super) fn transparent_outside_pattern(
    graph: &mut HirGraph,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut decode = HirDecodeImage::new();
    decode
        .data
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
            include_bytes!("../../../test-images/test_pattern_vertical.png").to_vec(),
        ))));
    let decoded = graph.add_node(decode);
    let mut spanned = HirSetImageSpan::new(DataType::COLOR_IMAGE);
    spanned.image.connect(decoded)?;
    spanned
        .outside
        .connect(graph.add_node(HirConstant::new(Outside::Transparent)));
    Ok(graph.add_node(spanned))
}

/// Outputs the pixels of `image` read as a function where each pixel of the render lies, read
/// back.
pub(super) fn set_pixels_read_as_a_function(
    graph: &mut HirGraph,
    image: OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let image_type = ValueFunctionType {
        encoding: Encoding::linear_color(AlphaEncoding::Premultiplied).into(),
        form: Form::FUNCTION_OF_A_POSITION_2D,
    };
    let read = {
        let mut read = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return image(position); }",
            "main",
            image_type.clone(),
            vec![(SlotId::new("image")?, image_type, InputKind::Ordinary)],
            CodeEnvironment::new(SharedModuleResolver::none(), None),
        )?;
        read.input_pin("image")?.connect(image)?;
        graph.add_node(read)
    };
    let pixels = {
        let mut pixels = HirImagePixels::new()?;
        pixels.image.connect(read)?;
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
    let read_back = graph.add_node(HirReadBack::of(pixels)?);
    graph.set_output(read_back);
    Ok(())
}

/// Every pixel opaque, and `expected`, as a colour value holds it, past the file's extent.
pub(super) fn verify_opaque_past_the_extent(run: &mut CheckRun, expected: [f32; 3]) -> Result<()> {
    let outputs = run.advance_to(0)?;
    let positions = outputs.column(ElementRole::Position.slot_id().as_str())?;
    let colors = outputs.column(ElementRole::Color.slot_id().as_str())?;
    let mut past_the_extent = 0;
    for (position, color) in (positions.element_values()?.iter()).zip(colors.element_values()?) {
        let (Value::Vector2(position), Value::Color(color)) = (position, &color) else {
            panic!("a pixel at {position:?} of colour {color:?}");
        };
        let position = position.0;
        verify!(
            color.a > 0.99,
            "the pixel at {position} has an alpha of {}, expected opaque",
            color.a
        );
        // Clear of the edge, which the filter blends with the file's texels.
        if position.x.abs() > HALF_WIDTH + 0.05 {
            past_the_extent += 1;
            let rgb = [color.r, color.g, color.b];
            let off =
                (rgb.iter().zip(expected)).any(|(got, expected)| (got - expected).abs() > 0.01);
            verify!(
                !off,
                "the pixel at {position}, past the file's extent, is {rgb:?}, expected {expected:?}"
            );
        }
    }
    verify!(
        past_the_extent > 0,
        "no pixel past the file's extent: the render is not wider than it"
    );
    Ok(())
}
