//! `DtnResizeImage` on an image already on the GPU - a shader's output -
//! where `resize_image`'s sources are files loaded on the CPU, which the op
//! uploads before resizing. A 16:9 gradient fitted into the 4:3 render size, so the bars
//! above and below it must come out transparent, cleared by the blit's own pass.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{DtnFullscreenPass, DtnInitialColorAttachment};
use compiler::ir::*;
use runtime::operations::{prelude::*, wgpu};
use slots::Encoding;
use slots::prelude::*;
use utils::ImageSize;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let gradient = {
        let attachment = {
            let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT);
            attachment.size.connect(
                graph.add_node(DtnConstant::new(ImageSizeValue(ImageSize::new(320, 180)?))),
            );
            attachment
                .clear_color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 1.0))));
            graph.add_node(attachment)
        };
        let mut pass = DtnFullscreenPass::new(
            GRADIENT_WGSL,
            wgpu::TextureFormat::Rgba8Unorm,
            TextureReads::NONE,
        )?;
        pass.label = Some("gradient".into());
        pass.color_attachment.connect(attachment);
        graph.add_node(pass)
    };

    let resize_image = {
        let mut resize = DtnResizeImage::new();
        resize.image.connect(gradient);
        resize
            .placement
            .connect(graph.add_node(DtnConstant::new(ResizePlacement::Fit)));
        resize
            .filter
            .connect(graph.add_node(DtnConstant::new(InterpolationFilter::Linear)));
        resize.target_size.connect(graph.render_size());
        graph.add_node(resize)
    };

    graph.set_output(resize_image);
    Ok(Box::new(graph))
}

/// Each corner a different color, so a flip or a crop shows.
const GRADIENT_WGSL: &str = r"
@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return vec4f(uv.x, uv.y, 0.5, 1.0);
}
";
