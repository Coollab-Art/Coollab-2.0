//! End-to-end exercise of the render pass's copy-on-consume: it draws a yellow
//! triangle *into* a blue `FlatColorImage` image (via a color attachment with
//! `LoadOp::Load`). That image aliases the shared `FlatColorLibrary` cache and
//! also feeds another reader, so the pass must render into a private deep copy
//! (`ImageData::deep_copy`), never into the producer's image. The output shows
//! the pristine blue on the left and the triangle-over-blue on the right; a
//! missing copy would show the triangle on both halves (and corrupt the
//! library's cached flat color). See
//! `126-In-Place Attachment Mutation and Copy Insertion.md`.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::DtnSideBySide;
use compiler::image::DtnSquareRenderSize;
use compiler::ir::*;
use compiler::pin::*;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.add_node(DtnSquareRenderSize::new()); // Square size so the two images fit side-by-side undistorted

    // The shared producer: a blue flat color (aliases the FlatColorLibrary cache).
    let blue = {
        let mut flat_color = DtnFlatColorImage::new();
        flat_color
            .color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 1., 1.))));
        flat_color.size.connect(render_size);
        graph.add_node(flat_color)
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
        let mut color_attachment = DtnColorAttachment::new();
        color_attachment.image.connect(blue);
        graph.add_node(color_attachment)
    };

    let render_pass = {
        let mut render_pass = DtnRenderPass::new();
        render_pass.label = Some("triangle over blue".into());
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        // Bufferless triangle (positions hardcoded in the vertex shader).
        render_pass
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(3))));
        render_pass.add_color_attachment("color", color_attachment);
        graph.add_node(render_pass)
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
