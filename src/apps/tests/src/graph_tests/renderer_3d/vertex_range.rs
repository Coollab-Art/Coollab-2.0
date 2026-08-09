use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass};
use compiler::ir::*;
use runtime::operations::{prelude::DtyUint, wgpu};
use values::prelude::*;
use variables::prelude::*;

const VERTEX_WGSL: &str = r"
@vertex
fn main(@location(0) position: vec2f) -> @builtin(position) vec4f {
    return vec4f(position, 0.0, 1.0);
}
";

const FRAGMENT_WGSL: &str = r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 1.0, 1.0);
}
";

/// Draws a sub-range of a vertex buffer holding three triangles, via the
/// `vertex_start`/`vertex_end` pins (partial-mesh draws; see
/// `130-Node Construction API.md`).
pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // The json5 sidecar overrides these per case to render a sub-range.
    let vertex_range_variable = |name: &str, default: u32| {
        DtnVariable::<DtyUint>::new(
            VariableId(name.to_owned()),
            NamedVariable {
                name: name.to_owned(),
                value: ValueWithMetadata::Uint(UintValue(default), UintMetadata::default()),
            },
        )
    };

    // Three triangles: left, center, right.
    let mut vertices = Vec::new();
    for x in [-0.5f32, 0.0, 0.5] {
        vertices.extend([
            // top
            x,
            0.2,
            // bottom left
            x - 0.2,
            -0.2,
            // bottom right
            x + 0.2,
            -0.2,
        ]);
    }

    let render_size = graph.add_node(DtnRenderSize);

    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(color_attachment)
    };

    let mesh_pass = {
        let mut pass = DtnMeshPass::new(VERTEX_WGSL, FRAGMENT_WGSL)?;
        pass.render_size.connect(render_size);
        pass.add_color_target(
            "color",
            wgpu::TextureFormat::Rgba8Unorm.into(),
            color_attachment,
        )?;
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vertices)?;
        pass.set_vertex_start(graph.add_node(vertex_range_variable("vertex_start", 0)));
        pass.set_vertex_end(graph.add_node(vertex_range_variable("vertex_end", 9)));
        graph.add_node(pass)
    };

    graph.set_output(mesh_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}
