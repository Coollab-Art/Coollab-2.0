//! A million random keys sorted on the GPU each frame (`HirSortByKeys`), new keys every frame so
//! every steady frame sorts: what the benchmark times. The image shows the sorted keys, each
//! pixel the key at its share of the way through them, row by row: a ramp from black to white,
//! smooth since the keys are uniform. A pixel whose key is above the next one is red, so a sort
//! leaving keys out of order shows.

use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::gpu_helpers::{HirAllInOneComputePass, TextureReads};
use compiler::hir_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::*;
use slots::prelude::IntegerValue;
use slots::{ClockRole, Encoding, InheritedRole, Stored};

const KEYS: i64 = 1_000_000;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let count = {
        let mut count = HirCountFromInteger::new("keys");
        count
            .integer
            .connect(graph.add_node(HirConstant::new(IntegerValue(KEYS))));
        graph.add_node(count)
    };
    let zeroed = |graph: &mut HirGraph| -> Result<_> {
        let zeroed = HirZeroedBuffer::new(Stored::INTEGER_U32, BufferLengthSlot::count(count))?;
        Ok(graph.add_node(zeroed))
    };
    let keys = {
        let mut keys = HirAllInOneComputePass::new(KEYS_WGSL, TextureReads::NONE, &[])?;
        keys.invocation_count_x.connect(count);
        keys.input_pin("frame")?
            .connect(graph.role_parameter(&InheritedRole::Clock(ClockRole::FrameIndex)))?;
        keys.input_pin("keys")?.connect(zeroed(&mut graph)?)?;
        keys.input_pin("values")?.connect(zeroed(&mut graph)?)?;
        graph.add_node(keys)
    };
    let sorted = {
        let mut sort = HirSortByKeys::new(
            keys.output_pin_named("keys")?.try_typed()?,
            KeyBits::All,
            KeyWordOutput::Returned,
        );
        sort.values.connect(
            keys.output_pin_named("values")?
                .try_typed::<DtyBuffer<DtyInteger>>()?,
        );
        graph.add_node(sort)
    };
    let render_size = graph.render_size();
    let drawn = {
        let mut draw = HirAllInOneComputePass::new(
            DRAW_WGSL,
            TextureReads::NONE,
            &[("ramp", Encoding::SRGB_STRAIGHT_IN_RANGE)],
        )?;
        draw.output_size()?.connect(render_size);
        one_invocation_per_pixel(&mut graph, &mut draw, render_size);
        draw.input_pin("sorted_keys")?
            .connect(sorted.output_pin_named("key_0")?)?;
        graph.add_node(draw)
    };
    graph.set_output(drawn.output_pin_named("ramp")?);
    Ok(Box::new(graph))
}

/// Each key a hash of its index and the frame, the same on every GPU; each value its index.
const KEYS_WGSL: &str = r"
struct Parameters { frame: i32 }
@group(0) @binding(0) var<uniform> parameters: Parameters;
@group(0) @binding(1) var<storage, read_write> keys: array<u32>;
@group(0) @binding(2) var<storage, read_write> values: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let index = id.x;
    if index >= arrayLength(&keys) { return; }
    var mixed = index * 747796405u + bitcast<u32>(parameters.frame) * 2891336453u + 1u;
    mixed = ((mixed >> ((mixed >> 28u) + 4u)) ^ mixed) * 277803737u;
    keys[index] = (mixed >> 22u) ^ mixed;
    values[index] = index;
}
";

const DRAW_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> sorted_keys: array<u32>;
@group(0) @binding(1) var ramp: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(ramp);
    if id.x >= size.x || id.y >= size.y { return; }
    let count = arrayLength(&sorted_keys);
    let pixel = id.y * size.x + id.x;
    let index = u32(f32(pixel) / f32(size.x * size.y) * f32(count - 1u));
    let key = sorted_keys[index];
    let gray = f32(key >> 8u) / 16777216.0;
    let out_of_order = index + 1u < count && key > sorted_keys[index + 1u];
    let color = select(vec4f(vec3f(gray), 1.0), vec4f(1.0, 0.0, 0.0, 1.0), out_of_order);
    textureStore(ramp, id.xy, color);
}
";
