use crate::CfnFullscreenPass;
use compiler_backend::ir::*;
use runtime::operations::prelude::DtyDepth;
use runtime::operations::wgpu;
use utils::Result;

/// A helper node that visualizes a depth texture as a grayscale color image, so
/// depth can be inspected / snapshot-tested / fed into an image consumer (a depth
/// texture can't be one directly - it is not filterable-float and can't go
/// through the ISF sampling path `side_by_side` uses). Returns a blackbox node
/// with a single `"depth"` input pin and one image output.
pub fn convert_depth_to_image() -> Result<IrNode> {
    let mut graph = IrnGraph::new();

    let depth = graph.add_boundary_input::<DtyDepth>("depth");
    let depth_size = graph.add_node(IrnImageSize::new(depth));

    // No clear color: the fullscreen pass overwrites every pixel anyway, so the
    // attachment loads the uninitialized image rather than clearing it.
    let color_attachment = {
        let mut init_image = IrnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
        init_image.input_pins.size.connect(depth_size);
        let init_image = graph.add_node(init_image);
        let mut color_attachment = IrnColorAttachment::new();
        color_attachment.input_pins.image.connect(init_image);
        graph.add_node(color_attachment)
    };

    let render_pass = {
        let mut pass = CfnFullscreenPass::new(DEPTH_VIS_FRAGMENT, wgpu::TextureFormat::Rgba8Unorm)?;
        pass.label = Some("Depth Visualization".into());
        pass.render_size.connect(depth_size);
        pass.color_attachment.connect(color_attachment);
        pass.input_pin("depth_texture")?.connect(depth)?;
        pass.add_to_graph(&mut graph)?
    };
    graph.set_output(render_pass);
    Ok(graph.into_node())
}

/// Reads the depth with `textureLoad` at the pixel's own position - no sampler
/// (a depth texture is not filterable), and the fullscreen `uv` goes unused.
const DEPTH_VIS_FRAGMENT: &str = r"
@group(0) @binding(0) var depth_texture: texture_depth_2d;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let depth = textureLoad(depth_texture, vec2<i32>(position.xy), 0);
    return vec4f(vec3f(depth), 1.0);
}
";
