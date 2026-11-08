//! A write-only storage texture wired to an existing image: the pass splats a
//! grid of white squares onto the loaded pattern, and every texel it does not
//! write keeps the pattern. A pass that started from a fresh target would
//! show the squares on garbage or black instead.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler::data_graph::*;
use compiler::gpu_helpers::DtnAllInOneComputePass;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::ImageSizeComponent;
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let image = {
        let mut image = DtnLoadImage::new();
        image
            .path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(image)
    };
    let image_size = graph.add_node(DtnImageSize::new(image));

    let dimension = |graph: &mut DataGraph, component| {
        let mut extract = DtnImageSizeComponent::new(component);
        extract.size.connect(image_size);
        graph.add_node(extract)
    };
    let width = dimension(&mut graph, ImageSizeComponent::Width);
    let height = dimension(&mut graph, ImageSizeComponent::Height);

    let splatted = {
        let mut pass = DtnAllInOneComputePass::new(COMPUTE_WGSL)?;
        pass.invocation_count_x.connect(width);
        pass.set_invocation_count_y(height);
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
