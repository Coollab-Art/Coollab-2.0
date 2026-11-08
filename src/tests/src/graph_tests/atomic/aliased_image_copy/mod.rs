//! End-to-end exercise of a render pass writing a shared image: it draws a
//! yellow triangle *into* a blue `FlatColorImage` image (via a color
//! attachment with `LoadOp::Load`) that also feeds another reader, so the
//! pass must render into a copy (`ImageData::into_writable`), never into the
//! image the other reader sees. The output shows the pristine blue on the
//! left and the triangle-over-blue on the right; a missing copy would show
//! the triangle on both halves. The image is a CPU one, which
//! `into_writable` copies whoever holds it, so this does not guard the rule
//! that decides between in place and a copy - who holds the texture: the
//! runtime's `in_place` unit tests pin that. See `225-Ownership and In-Place
//! Writes.md`.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnSquareRenderSize;
use compiler::ir::*;
use compiler::pin::*;
use isf::DtnSideBySide;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.add_node(DtnSquareRenderSize::new());

    // The shared producer: a blue flat color, cached and read twice.
    let blue = {
        let mut blue = DtnFlatColorImage::new();
        blue.color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 1., 1.))));
        blue.size.connect(render_size);
        graph.add_node(blue)
    };

    // A pass drawing a yellow triangle over the blue image (LoadOp::Load - no
    // clear color on the attachment - so the blue background must survive).
    let vertex = graph.add_node(DtnShaderModule::wgsl(
        r"
@vertex
fn main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    var positions = array<vec2f, 3>(
        vec2f(-0.8, -0.8),
        vec2f(0.8, -0.8),
        vec2f(0.0, 0.8),
    );
    return vec4f(positions[index], 0.0, 1.0);
}",
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(DtnShaderModule::wgsl(
        r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 1.0, 0.0, 1.0);
}",
        ShaderStage::Fragment,
    ));
    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        graph.add_node(pipeline)
    };

    let color_attachment = {
        let mut attachment = DtnColorAttachment::new();
        attachment.image.connect(blue);
        graph.add_node(attachment)
    };

    let render_pass = {
        let mut pass = DtnRenderPass::new();
        pass.label = Some("triangle over blue".into());
        pass.pipeline.connect(pipeline);
        // Bufferless triangle (positions hardcoded in the vertex shader).
        pass.set_vertex_end(graph.add_node(DtnConstant::new(IntValue(3))));
        pass.add_color_attachment("color", color_attachment);
        graph.add_node(pass)
    };

    // Left: the blue image read directly (borrowed - must stay pristine).
    // Right: the pass's output (blue with the triangle drawn over).
    let side_by_side = {
        let mut side_by_side = DtnSideBySide::new();
        side_by_side.add_image(blue.into_output_pin())?;
        side_by_side.add_image(render_pass.output_pin_named("color")?)?;
        graph.add_node(side_by_side)
    };
    graph.set_output(side_by_side);

    Ok(Box::new(graph))
}
