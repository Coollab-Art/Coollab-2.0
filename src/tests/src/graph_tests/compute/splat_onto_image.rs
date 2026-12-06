//! A write-only storage texture wired to an existing image: the pass splats a
//! grid of white squares onto the loaded pattern, and every texel it does not
//! write keeps the pattern. A pass that started from a fresh target would
//! show the squares on garbage or black instead.

use crate::Result;
use crate::graph_tests::load_horizontal_pattern;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::gpu_helpers::HirAllInOneComputePass;
use compiler::gpu_helpers::TextureReads;
use compiler::hir_graph::*;
use compiler::ir::*;
use slots::Encoding;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let image = load_horizontal_pattern(&mut graph);
    let image_size = graph.add_node(HirImageSize::new(image.clone()));

    let splatted = {
        let mut pass = HirAllInOneComputePass::new(
            COMPUTE_WGSL,
            TextureReads::NONE,
            &[("canvas", Encoding::SRGB_STRAIGHT_IN_RANGE)],
        )?;
        one_invocation_per_pixel(&mut graph, &mut pass, image_size);
        pass.input_pin("canvas")?.connect(image)?;
        graph.add_node(pass)
    };
    graph.set_output(splatted.output_pin_named("canvas")?);

    Ok(Box::new(graph))
}

const COMPUTE_WGSL: &str = r"
@group(0) @binding(0) var canvas: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(canvas);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    // A square in the middle fifth of each cell of a 6x4 grid, in integers so
    // every GPU lights the same texels; the shader writes nothing elsewhere.
    let cell_size = size / vec2u(6u, 4u);
    let in_cell = (id.xy % cell_size) * 5u / cell_size;
    if in_cell.x != 2u || in_cell.y != 2u {
        return;
    }
    textureStore(canvas, id.xy, vec4f(1.0));
}
";
