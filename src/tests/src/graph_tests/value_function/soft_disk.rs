//! A single ValueFunction of a position, baked at the root: a light orange disk of radius 0.5 of
//! half the image's height, centred, its edge fading out by radius 0.7 into a transparent
//! background.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::{CodeEnvironment, SharedModuleResolver};
use slots::{AlphaEncoding, Encoding, Form};

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let disk = graph.add_node(HirValueFunction::new(
        r"
        fn main(position: vec2f) -> vec4f {
    let coverage = 1.0 - smoothstep(0.5, 0.7, length(position));
    return vec4f(1.0, 0.5, 0.1, 1.0) * coverage;
        }
        ",
        "main",
        ValueFunctionType {
            encoding: Encoding::linear_color(AlphaEncoding::Premultiplied).into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        },
        vec![],
        CodeEnvironment::new(SharedModuleResolver::none(), None),
    )?);
    graph.set_output(disk);
    Ok(Box::new(graph))
}
