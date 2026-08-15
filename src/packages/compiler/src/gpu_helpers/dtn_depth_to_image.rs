use crate::data_graph::*;
use crate::gpu_helpers::DtnAllInOneFullscreenPass;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyDepth, DtyImage};
use runtime::operations::wgpu;
use utils::Result;

/// Visualizes a depth texture as a grayscale color image, so depth can be
/// inspected / snapshot-tested / fed into an image consumer (a depth texture
/// can't be one directly - it is not filterable-float and can't go through the
/// ISF sampling path `DtnSideBySide` uses). The output image takes the depth
/// texture's own size.
#[derive(Debug, Clone, DataNode)]
pub struct DtnDepthToImage {
    pub label: Option<String>,
    pub depth: InputPin<DtyDepth>,
}

impl DtnDepthToImage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl DtnDepthToImage {
    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::Image)]
    }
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

impl TypedDataNode for DtnDepthToImage {
    type Outputs = Result<OutputPin<DtyImage>>;
    /// Appends the visualization's IR nodes into `graph`, returning the
    /// grayscale image. The `depth` pin must be connected first.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let depth = self
            .depth
            .producer()
            .ok_or("the 'depth' pin is unplugged - connect it before expand_into")?;
        let depth_size = graph.add_node(DtnImageSize::new(depth));

        // No clear color: the fullscreen pass overwrites every pixel anyway, so
        // the attachment loads the uninitialized image rather than clearing it.
        let color_attachment = {
            let init_image = {
                let mut init_image = DtnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
                init_image.size.connect(depth_size);
                graph.add_node(init_image)
            };
            let mut color_attachment = DtnColorAttachment::new();
            color_attachment.image.connect(init_image);
            graph.add_node(color_attachment)
        };

        let mut pass =
            DtnAllInOneFullscreenPass::new(DEPTH_VIS_FRAGMENT, wgpu::TextureFormat::Rgba8Unorm)?;
        pass.label = Some(self.label.unwrap_or_else(|| "Depth Visualization".into()));
        pass.render_size.connect(depth_size);
        pass.color_attachment.connect(color_attachment);
        pass.input_pin("depth_texture")?.connect(depth)?;
        graph.add_node(pass)
    }
}
