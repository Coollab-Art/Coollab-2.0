//! `instancing.rs` built through `DtnGeometryPass` instead of raw nodes - same
//! scene, so the two share reference images and any pixel difference is a bug in
//! the composite. Covers what the node cannot get from reflection: a per-instance
//! step mode, and the `instance_start`/`instance_end` pins driven by variables.

use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::{DtnGeometryPass, DtnInitialColorAttachment};
use runtime::operations::{prelude::DtyUint, wgpu};
use values::prelude::*;
use variables::prelude::*;

const VERTEX_WGSL: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
};

@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) offset: vec2f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position + offset, 0.0, 1.0);
    return out;
}
";

const FRAGMENT_WGSL: &str = r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 1.0, 1.0);
}
";

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // The json5 sidecar overrides these per case to render a sub-range.
    let instance_range_variable = |name: &str, default: u32| {
        DtnVariable::<DtyUint>::new(
            VariableId(name.to_owned()),
            NamedVariable {
                name: name.to_owned(),
                value: ValueWithMetadata::Uint(UintValue(default), UintMetadata::default()),
            },
        )
    };

    let vertices = vec![
        0.0f32, 0.2, // top
        -0.2, -0.2, // bottom left
        0.2, -0.2, // bottom right
    ];

    let instances = vec![
        -0.5f32, 0.0, // instance 0: left
        0.0, 0.0, // instance 1: center
        0.5, 0.0, // instance 2: right
    ];

    let render_size = graph.add_node(DtnRenderSize);

    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(color_attachment)
    };

    let geometry_pass = {
        let mut pass = DtnGeometryPass::new(VERTEX_WGSL, FRAGMENT_WGSL)?;
        pass.render_size.connect(render_size);
        pass.add_color_target("color", wgpu::TextureFormat::Rgba8Unorm, color_attachment);
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vertices)?;
        pass.add_vertex_buffer(&["offset"], wgpu::VertexStepMode::Instance, instances)?;
        // `vertex_end` is left absent: the three vertices the buffer holds are
        // exactly what we want drawn.
        pass.set_instance_start(graph.add_node(instance_range_variable("instance_start", 0)));
        pass.set_instance_end(graph.add_node(instance_range_variable("instance_end", 3)));
        graph.add_node(pass)
    };

    graph.set_output(geometry_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}
