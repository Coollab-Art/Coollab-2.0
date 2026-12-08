//! A ValueFunction calling another, baked at the root: a radial gradient - 0 at the centre, 1 at
//! its radius, a uniform - read through a colour map, from green at the centre to red beyond the
//! radius, both with half blue: a mint centre in a magenta field. The disk is round at any aspect
//! ratio, of radius 0.8 of half the image's height, centred: the frame `y` from -1 at the bottom
//! to 1 at the top.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::{CodeEnvironment, SharedModuleResolver};
use slots::prelude::*;
use slots::{AlphaEncoding, Encoding, Form, InputKind, SlotId};

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let radius = graph.add_node(HirConstant::new(NumberValue(0.8)));
    let gradient = {
        let mut gradient = radial_gradient()?;
        gradient.input_pin("radius")?.connect(radius)?;
        graph.add_node(gradient)
    };
    let color_map = {
        let mut map = color_map()?;
        map.input_pin("gradient")?.connect(gradient)?;
        graph.add_node(map)
    };
    graph.set_output(color_map);
    Ok(Box::new(graph))
}

const NUMBER: Encoding = Encoding::Number;

fn radial_gradient() -> Result<HirValueFunction> {
    HirValueFunction::new(
        "fn main(position: vec2f) -> f32 { return length(position) / radius(); }",
        "main",
        ValueFunctionType {
            encoding: NUMBER.into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        },
        vec![(
            SlotId::new("radius")?,
            ValueFunctionType {
                encoding: NUMBER.into(),
                form: Form::Value,
            },
            InputKind::Ordinary,
        )],
        CodeEnvironment::new(SharedModuleResolver::none(), None),
    )
}

fn color_map() -> Result<HirValueFunction> {
    HirValueFunction::new(
        "fn main(position: vec2f) -> vec4f { let t = clamp(gradient(position), 0.0, 1.0); return vec4f(t, 1.0 - t, 0.5, 1.0); }",
        "main",
        ValueFunctionType {
            encoding: Encoding::linear_color(AlphaEncoding::Premultiplied).into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        },
        vec![(
            SlotId::new("gradient")?,
            ValueFunctionType {
                encoding: NUMBER.into(),
                form: Form::FUNCTION_OF_A_POSITION_2D,
            },
            InputKind::Ordinary,
        )],
        CodeEnvironment::new(SharedModuleResolver::none(), None),
    )
}
