//! The simplest compute pass: no inputs at all, one storage texture the pass
//! gets a fresh target for and fills. Proves the dispatch reaches every pixel - including the
//! partial workgroups at the right and bottom edges, since the render size is
//! not a multiple of the shader's `@workgroup_size(8, 8)`. A wrong
//! invocation->workgroup ceil-div leaves those edges black.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::DtnAllInOneComputePass;
use compiler::ir::*;
use runtime::operations::prelude::ImageSizeComponent;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let render_size = graph.add_node(DtnRenderSize);

    let dimension = |graph: &mut DataGraph, component| {
        let mut extract = DtnImageSizeComponent::new(component);
        extract.size.connect(render_size);
        graph.add_node(extract)
    };
    let width = dimension(&mut graph, ImageSizeComponent::Width);
    let height = dimension(&mut graph, ImageSizeComponent::Height);

    let compute_pass = {
        let mut pass = DtnAllInOneComputePass::new(COMPUTE_WGSL)?;
        pass.output_size()?.connect(render_size);
        pass.invocation_count_x.connect(width);
        pass.set_invocation_count_y(height);
        graph.add_node(pass)
    };

    graph.set_output(compute_pass.output_pin_named("gradient")?);

    Ok(Box::new(graph))
}

// The bounds check is the shader's job: the last workgroup of each row/column
// runs past the image when the size isn't a multiple of 8.
const COMPUTE_WGSL: &str = r"
@group(0) @binding(0) var gradient: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(gradient);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let uv = vec2f(id.xy) / vec2f(size);
    // One checker cell per workgroup, so a workgroup that never ran shows up as
    // a hole in the pattern rather than as a subtle gradient artifact.
    let checker = f32((id.x / 8u + id.y / 8u) % 2u) * 0.4;
    textureStore(gradient, id.xy, vec4f(uv.x, uv.y, checker, 1.0));
}
";
