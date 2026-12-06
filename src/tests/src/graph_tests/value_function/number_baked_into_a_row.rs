//! A function of a number baked into a row of 4 texels, then sampled back as a function of the
//! number (`HirSampleImage`), which the root shows as a ramp across the width: four bands - red,
//! green, blue, white - each pure at its texel's centre (1/8, 3/8, 5/8, 7/8 of the width),
//! blended bilinearly between two centres and flat from the outer centres to the edges. A ramp
//! shifted or squeezed shows texels spanning a wrong part of [0, 1].

use crate::Result;
use compiler::gpu_helpers::HirBake;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::{CodeEnvironment, SharedModuleResolver};
use slots::prelude::*;
use slots::{AlphaEncoding, Encoding, Form, Parameter, Parameters, ValueType};
use utils::ImageSize;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let bands = graph.add_node(HirValueFunction::new(
        r"
        fn main(t: f32) -> vec4f {
    let band = clamp(i32(floor(t * 4.0)), 0, 3);
    let colors = array(
        vec4f(1.0, 0.0, 0.0, 1.0),
        vec4f(0.0, 1.0, 0.0, 1.0),
        vec4f(0.0, 0.0, 1.0, 1.0),
        vec4f(1.0, 1.0, 1.0, 1.0),
    );
    return colors[band];
        }
        ",
        "main",
        of_a_number()?,
        vec![],
        CodeEnvironment::new(SharedModuleResolver::none(), None),
    )?);
    let baked = {
        let mut bake = HirBake::new(of_a_number()?)?;
        bake.function.connect(bands)?;
        bake.resolution
            .connect(graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new(4, 1)?))));
        graph.add_node(bake)
    };
    let sampled = {
        let mut sample = HirSampleImage::new(baked.pin_type().data()?.clone(), of_a_number()?)?;
        sample.image.connect(baked)?;
        graph.add_node(sample)
    };
    graph.set_output(sampled);
    Ok(Box::new(graph))
}

/// A colour of a number.
fn of_a_number() -> Result<ValueFunctionType> {
    Ok(ValueFunctionType {
        encoding: Encoding::linear_color(AlphaEncoding::Premultiplied),
        form: Form::Function {
            parameters: Parameters::new(vec![Parameter {
                id: "t".into(),
                value_type: ValueType::Number,
            }])?,
        },
    })
}
