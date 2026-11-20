//! Draws a sub-range of a vertex buffer holding three triangles, via the
//! `vertex_start`/`vertex_end` pins (partial-mesh draws; see
//! `130-Node Construction API.md`). The full range shows three magenta
//! triangles; the config's inputs narrow it to a subset of them.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass};
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::operations::{prelude::DtyInteger, wgpu};
use slots::Encoding;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.render_size();

    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(attachment)
    };

    let mesh_pass = {
        let mut pass = DtnMeshPass::new(VERTEX_WGSL, FRAGMENT_WGSL, TextureReads::NONE)?;
        pass.add_color_target(
            "color",
            wgpu::TextureFormat::Rgba8Unorm.into(),
            color_attachment,
        )?;
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["position"],
            wgpu::VertexStepMode::Vertex,
            three_triangles(),
        )?;
        pass.set_vertex_start(integer_input(&mut graph, "vertex_start", 0));
        pass.set_vertex_end(integer_input(&mut graph, "vertex_end", 9));
        graph.add_node(pass)
    };

    graph.set_output(mesh_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}

/// Three small triangles side by side - left, center, right - as `[X, Y]` per
/// vertex, so a drawn range of 0..9 covers all three and 0..3 covers only the
/// left one.
fn three_triangles() -> Vec<f32> {
    let mut vertices = Vec::new();
    for x in [-0.5f32, 0.0, 0.5] {
        #[rustfmt::skip]
        vertices.extend([
            x      ,  0.2,  // top
            x - 0.2, -0.2, // bottom left
            x + 0.2, -0.2, // bottom right
        ]);
    }
    vertices
}

/// The json5 config overrides these per variant to render a sub-range.
fn integer_input(graph: &mut DataGraph, name: &str, default: u32) -> OutputPin<DtyInteger> {
    graph.add_parameter_with_metadata(
        name,
        ValueMetadata::Integer(IntegerMetadata {
            default: default.into(),
            ..IntegerMetadata::default()
        }),
    )
}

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
