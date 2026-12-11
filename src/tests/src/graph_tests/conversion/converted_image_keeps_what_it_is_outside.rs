//! `test_pattern_vertical.png`, tall, repeating outside its extent, converted on its wire into an
//! input storing opaque colours (its alpha composited over black), then read as a function where
//! each pixel of the wide render lies: the bands on its sides show the pattern copied edge to edge,
//! as the file does unconverted (`value_function/image_past_its_extent`'s `repeat`). What an image
//! is outside its extent is its producer's, which converting its texels keeps: stretched edge
//! pixels on the sides would be the conversion's bake clamping it.

use crate::Result;
use compiler::convert;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::PinType;
use compiler::{CodeEnvironment, SharedModuleResolver};
use runtime::operations::prelude::{DataType, Outside};
use slots::{
    AlphaEncoding, AlphaRemoval, Backdrop, Encoding, Form, Format, InputKind, LeafType,
    ResolvedConversion, SlotId, SlotType, Stored, ValueType,
};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let pattern = {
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
            .connect(graph.add_node(HirConstant::new(Outside::Repeat)));
        graph.add_node(spanned)
    };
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
        read.input_pin("image")?.connect(converted)?;
        graph.add_node(read)
    };
    graph.set_output(read);
    Ok(Box::new(graph))
}
