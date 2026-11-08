//! Two dispatches accumulating into one storage buffer, then a third drawing
//! it: the first adds a ramp to 64 zeroed values, the second stripes on top,
//! and the third draws value N as the gray of the Nth column band. The picture
//! is a ramp crossed by brighter stripes - the first dispatch alone would draw
//! a smooth ramp, and a second dispatch writing into a fresh buffer the stripes
//! alone, on black.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::DtnAllInOneComputePass;
use compiler::ir::*;
use compiler::pin::IntoOutputPin;
use runtime::operations::prelude::ImageSizeComponent;
use values::prelude::*;

const VALUE_COUNT: i64 = 64;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let render_size = graph.add_node(DtnRenderSize);

    let values = {
        let mut values = DtnZeroedBuffer::new();
        values
            .size_in_bytes
            .connect(graph.add_node(DtnConstant::new(IntValue(VALUE_COUNT * 4))));
        graph.add_node(values)
    };
    let ramp = add_to(&mut graph, ADD_RAMP_WGSL, values)?;
    let striped_ramp = add_to(&mut graph, ADD_STRIPES_WGSL, ramp)?;

    let dimension = |graph: &mut DataGraph, component| {
        let mut extract = DtnImageSizeComponent::new(component);
        extract.size.connect(render_size);
        graph.add_node(extract)
    };
    let width = dimension(&mut graph, ImageSizeComponent::Width);
    let height = dimension(&mut graph, ImageSizeComponent::Height);
    let drawn = {
        let mut pass = DtnAllInOneComputePass::new(DRAW_WGSL)?;
        pass.output_size()?.connect(render_size);
        pass.invocation_count_x.connect(width);
        pass.set_invocation_count_y(height);
        pass.input_pin("values")?.connect(striped_ramp)?;
        graph.add_node(pass)
    };
    graph.set_output(drawn.output_pin_named("image")?);

    Ok(Box::new(graph))
}

/// One dispatch of `wgsl` over every value, adding to `values` - the
/// buffer it writes.
fn add_to(
    graph: &mut DataGraph,
    wgsl: &str,
    values: impl IntoOutputPin,
) -> Result<compiler::pin::OutputPin<compiler::pin::TypedAtConstruction>> {
    let mut pass = DtnAllInOneComputePass::new(wgsl)?;
    pass.invocation_count_x
        .connect(graph.add_node(DtnConstant::new(IntValue(VALUE_COUNT))));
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
