//! End-to-end exercise of a render pass writing a shared image: it draws a
//! yellow triangle *into* a blue image (via a color attachment with
//! `LoadOp::Load`) that also feeds another reader, so the pass must render
//! into a copy (`ImageData::into_writable`), never into the texture the other
//! reader sees. The output shows the pristine blue on the left and the
//! triangle-over-blue on the right; a write into the shared image would show
//! the triangle on both halves. See `225-Ownership and In-Place Writes.md`.
//!
//! Two sources, one per kind of shared image, sharing one reference since
//! both must render the same picture. The graph is static, so only frame 0
//! runs the passes; frame 5 is served from the cache.
//! - `test_cpu_image`: the blue is a CPU image (`HirFlatColorImage`). The
//!   side-by-side also holds it, so the pass goes through its shared upload
//!   and writes a copy of it; the side-by-side then finds that upload, so the
//!   pixels are uploaded once. This source fails if the pass writes into the
//!   upload the side-by-side reads.
//! - `test_gpu_image`: the blue is a texture, from a pass that only clears.
//!   It is a texture the runtime could write in place, so this source fails
//!   if the runtime ever does while someone else still holds it.

use crate::Result;
use compiler::gpu_helpers::HirInitialColorAttachment;
use compiler::hir_graph::*;
use compiler::image::HirSquareRenderSize;
use compiler::ir::*;
use compiler::pin::*;
use isf::HirSideBySide;
use runtime::operations::prelude::{DtyColorImage, DtyImageSize, DtyRenderPipeline, ShaderStage};
use runtime::operations::wgpu;
use slots::prelude::*;
use slots::{LeafType, Stored};

pub fn test_cpu_image() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let render_size = graph.add_node(HirSquareRenderSize::new());
    let pipeline = yellow_triangle_pipeline(&mut graph);
    let blue = {
        let mut blue = HirFlatColorImage::new();
        blue.color.connect(graph.add_node(HirConstant::new(BLUE)));
        blue.size.connect(render_size);
        graph.add_node(blue)
    };
    let side_by_side = blue_beside_triangle_over_it(&mut graph, blue, pipeline)?;
    graph.set_output(side_by_side);
    Ok(Box::new(graph))
}

pub fn test_gpu_image() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let render_size = graph.add_node(HirSquareRenderSize::new());
    let pipeline = yellow_triangle_pipeline(&mut graph);
    let blue = cleared_to_blue(&mut graph, render_size, pipeline)?;
    let side_by_side = blue_beside_triangle_over_it(&mut graph, blue, pipeline)?;
    graph.set_output(side_by_side);
    Ok(Box::new(graph))
}

const BLUE: ColorValue = ColorValue {
    r: 0.,
    g: 0.,
    b: 1.,
    a: 1.,
};

/// Left: `blue` read directly (must stay pristine). Right: a pass's output,
/// the triangle drawn over `blue` (`LoadOp::Load` - no clear color on the
/// attachment - so the blue background must survive).
fn blue_beside_triangle_over_it(
    graph: &mut HirGraph,
    blue: OutputPin<DtyColorImage>,
    pipeline: OutputPin<DtyRenderPipeline>,
) -> Result<OutputPin<DtyColorImage>> {
    let triangle_over_blue = {
        let attachment = {
            let mut attachment = HirColorAttachment::new();
            attachment.image.connect(blue);
            graph.add_node(attachment)
        };
        let mut pass = HirRenderPass::new();
        pass.label = Some("triangle over blue".into());
        pass.pipeline.connect(pipeline);
        pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(3))));
        pass.add_color_attachment("color", attachment, LeafType::COLOR_OF_A_POSITION_2D);
        graph.add_node(pass).output_pin_named("color")?
    };
    let mut side_by_side = HirSideBySide::new();
    side_by_side.add_image(blue);
    side_by_side.add_image(triangle_over_blue)?;
    Ok(graph.add_node(side_by_side))
}

/// A texture from a pass that clears it to blue and draws nothing.
fn cleared_to_blue(
    graph: &mut HirGraph,
    render_size: OutputPin<DtyImageSize>,
    pipeline: OutputPin<DtyRenderPipeline>,
) -> Result<OutputPin<DtyColorImage>> {
    let attachment = {
        let mut attachment = HirInitialColorAttachment::new(Stored::SRGB_U8_STRAIGHT);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(HirConstant::new(BLUE)));
        graph.add_node(attachment)
    };
    let mut pass = HirRenderPass::new();
    pass.label = Some("blue".into());
    pass.pipeline.connect(pipeline);
    pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(0))));
    pass.add_color_attachment("color", attachment, LeafType::COLOR_OF_A_POSITION_2D);
    graph
        .add_node(pass)
        .output_pin_named("color")?
        .try_typed::<DtyColorImage>()
}

/// A yellow triangle, its positions hardcoded in the vertex shader.
fn yellow_triangle_pipeline(graph: &mut HirGraph) -> OutputPin<DtyRenderPipeline> {
    let vertex = graph.add_node(HirShaderModule::wgsl(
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
    let fragment = graph.add_node(HirShaderModule::wgsl(
        r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 1.0, 0.0, 1.0);
}",
        ShaderStage::Fragment,
    ));
    let mut pipeline = HirRenderPipeline::new();
    pipeline.add_color_target(wgpu::TextureFormat::Rgba8Unorm);
    pipeline.vertex_shader.connect(vertex);
    pipeline.fragment_shader.connect(fragment);
    graph.add_node(pipeline)
}
