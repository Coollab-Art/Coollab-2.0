//! End-to-end exercise of the render pass's copy-on-consume: it draws a yellow
//! triangle *into* a blue `FlatColor` image (via a color attachment with
//! `LoadOp::Load`). That image aliases the shared `ImageLibrary` cache and
//! also feeds another reader, so the pass must render into a private deep copy
//! (`ImageData::deep_copy`), never into the producer's image. The output shows
//! the pristine blue on the left and the triangle-over-blue on the right; a
//! missing copy would show the triangle on both halves (and corrupt the
//! library's cached flat color). See
//! `126-In-Place Attachment Mutation and Copy Insertion.md`.

use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::side_by_side;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut ctx = IrConstructionCtx::default();
    let mut graph = IrnGraph::new();

    let render_size = graph.add_node(IrnRenderSize);

    // The shared producer: a blue flat color (aliases the ImageLibrary cache).
    let blue = {
        let mut flat_color = IrnFlatColor::new();
        flat_color
            .input_pins
            .color
            .connect(graph.add_node(IrnConstant::new(ColorValue {
                r: 0.,
                g: 0.,
                b: 1.,
                a: 1.,
            })));
        flat_color.input_pins.size.connect(render_size);
        graph.add_node(flat_color)
    };

    // A pass drawing a yellow triangle over the blue image (LoadOp::Load - no
    // clear color on the attachment - so the blue background must survive).
    let vertex = graph.add_node(IrnShaderModule::wgsl(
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
    let fragment = graph.add_node(IrnShaderModule::wgsl(
        r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 1.0, 0.0, 1.0);
}",
        ShaderStage::Fragment,
    ));
    let pipeline = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        graph.add_node(pipeline)
    };

    let color_attachment = {
        let mut color_attachment = IrnColorAttachment::new();
        color_attachment.input_pins.image.connect(blue);
        graph.add_node(color_attachment)
    };

    let render_pass = {
        let mut render_pass = IrnRenderPass::new();
        render_pass.label = Some("triangle over blue".into());
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        // Bufferless triangle (positions hardcoded in the vertex shader).
        render_pass
            .vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(3))));
        render_pass.add_color_attachment("color", color_attachment);
        graph.add_node(render_pass)
    };

    // Left: the blue image read directly (borrowed - must stay pristine).
    // Right: the pass's output (blue with the triangle drawn over).
    let output = {
        let mut side_by_side = side_by_side(&mut ctx, 2)?;
        side_by_side.input_pin("image_0")?.connect(blue)?;
        side_by_side
            .input_pin("image_1")?
            .connect(render_pass.output_pin_named("color")?)?;
        graph.add_node(side_by_side).output_pin()?
    };
    graph.set_output(output);

    Ok(ctx.finish(graph))
}
