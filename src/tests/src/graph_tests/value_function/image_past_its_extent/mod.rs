//! An image read as a function past its extent: `test_pattern_vertical.png`, tall, spanning the
//! height of a 2:1 render, centred, read where each pixel lies by a ValueFunction baked at the
//! root. A wide band on each side lies past the image's extent, where it is what the root's input
//! `outside` says: nothing over the transparent background (`transparent`), the pattern flipped
//! at each of its edges (`mirror`), copied edge to edge (`repeat`), or its edge pixels stretched
//! (`clamp`). The pattern itself stays where it is in all four, filtered as it is between texels.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::{CodeEnvironment, SharedModuleResolver};
use runtime::operations::prelude::{DataType, DtyOutside, Outside};
use slots::{AlphaEncoding, Encoding, EnumValueBridge, Form, InputKind, SlotId};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let outside = graph.add_parameter_with_default::<DtyOutside>(
        "outside",
        Outside::Transparent.to_value(),
        Outside::editing_spec(),
    );
    let image = {
        let mut decode = HirDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
                include_bytes!("../../../../test-images/test_pattern_vertical.png").to_vec(),
            ))));
        let decoded = graph.add_node(decode);
        let mut spanned = HirSetImageSpan::new(DataType::COLOR_IMAGE);
        spanned.image.connect(decoded)?;
        spanned.outside.connect(outside);
        graph.add_node(spanned)
    };
    let image_type = ValueFunctionType {
        encoding: Encoding::linear_color(AlphaEncoding::Premultiplied).into(),
        form: Form::FUNCTION_OF_A_POSITION_2D,
    };
    let mut read = HirValueFunction::new(
        "fn main(position: vec2f) -> vec4f { return image(position); }",
        "main",
        image_type.clone(),
        vec![(SlotId::new("image")?, image_type, InputKind::Ordinary)],
        CodeEnvironment::new(SharedModuleResolver::none(), None),
    )?;
    read.input_pin("image")?.connect(image)?;
    let read = graph.add_node(read);
    graph.set_output(read);
    Ok(Box::new(graph))
}
