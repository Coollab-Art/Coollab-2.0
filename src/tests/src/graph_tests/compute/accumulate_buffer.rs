//! Two dispatches accumulating into one storage buffer, then a third drawing
//! it: the first adds a ramp to 64 zeroed values, the second stripes on top,
//! and the third draws value N as the gray of the Nth column band. The picture
//! is a ramp crossed by brighter stripes - the first dispatch alone would draw
//! a smooth ramp, and a second dispatch writing into a fresh buffer the stripes
//! alone, on black.

use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::gpu_helpers::HirAllInOneComputePass;
use compiler::gpu_helpers::TextureReads;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use slots::prelude::*;
use slots::{Encoding, Stored};

const VALUE_COUNT: i64 = 64;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let values = zeroed_values(&mut graph)?;
    let ramp = dispatch_adding_into(&mut graph, ADD_RAMP_WGSL, values)?;
    let striped_ramp = dispatch_adding_into(&mut graph, ADD_STRIPES_WGSL, ramp)?;
    let drawn = draw(&mut graph, striped_ramp)?;
    graph.set_output(drawn);
    Ok(Box::new(graph))
}

/// `VALUE_COUNT` zeroed `f32`s.
fn zeroed_values(graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
    let values = HirZeroedBuffer::new(
        Stored::NUMBER_F32,
        BufferLengthSlot::count(graph.add_node(HirConstant::new(IntegerValue(VALUE_COUNT)))),
    )?;
    Ok(graph.add_node(values))
}

/// `values` drawn as column bands, one invocation per pixel.
fn draw(
    graph: &mut HirGraph,
    values: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let render_size = graph.render_size();
    let mut pass = HirAllInOneComputePass::new(
        DRAW_WGSL,
        TextureReads::NONE,
        &[("image", Encoding::SRGB_STRAIGHT_IN_RANGE)],
    )?;
    pass.output_size()?.connect(render_size);
    one_invocation_per_pixel(graph, &mut pass, render_size);
    pass.input_pin("values")?.connect(values)?;
    graph.add_node(pass).output_pin_named("image")
}

/// One dispatch of `wgsl` over every value, adding to `values` - the
/// buffer it writes.
fn dispatch_adding_into(
    graph: &mut HirGraph,
    wgsl: &str,
    values: impl IntoOutputPin,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut pass = HirAllInOneComputePass::new(wgsl, TextureReads::NONE, &[])?;
    pass.invocation_count_x
        .connect(graph.add_node(HirConstant::new(IntegerValue(VALUE_COUNT))));
    pass.input_pin("values")?.connect(values)?;
    graph.add_node(pass).output_pin_named("values")
}

const ADD_RAMP_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> values: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let count = arrayLength(&values);
    if id.x >= count {
        return;
    }
    values[id.x] += 0.75 * f32(id.x) / f32(count - 1u);
}
";

const ADD_STRIPES_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> values: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&values) {
        return;
    }
    values[id.x] += select(0.0, 0.25, (id.x / 8u) % 2u == 1u);
}
";

const DRAW_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> values: array<f32>;
@group(0) @binding(1) var image: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(image);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let value = values[id.x * arrayLength(&values) / size.x];
    textureStore(image, id.xy, vec4f(value, value, value, 1.0));
}
";
