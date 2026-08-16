//! `SamplerAddressMode` (Clamp / Repeat / MirrorRepeat, selected per variant by a
//! variable). The fragment shader remaps the fullscreen `uv` to `[-0.5, 1.5]` so
//! most of the picture is outside the image, leaving the address mode to decide
//! what that area shows.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnAllInOneFullscreenPass, DtnInitialColorAttachment};
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::{
    prelude::{DtySamplerAddressMode, MipmapMode, SamplerAddressMode, SamplerFilter},
    wgpu,
};
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let image = {
        let mut image = DtnLoadImage::new();
        image
            .path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(image)
    };

    let sampler = {
        let mut sampler = DtnSampler::new();
        let linear = graph.add_node(DtnConstant::new(SamplerFilter::Linear));
        sampler.magnification.connect(linear);
        sampler.minification.connect(linear);
        // The pass minifies the pattern ~2x, so read the mip chain.
        sampler
            .mipmap_mode
            .connect(graph.add_node(DtnConstant::new(MipmapMode::Linear)));
        sampler.set_address_mode(graph.add_node(DtnVariable::<DtySamplerAddressMode>::new(
            VariableId("address_mode".to_owned()),
            NamedVariable {
                name: "address_mode".to_owned(),
                value: SamplerAddressMode::Clamp.into(),
            },
        )));
        graph.add_node(sampler)
    };

    let render_size = graph.add_node(DtnRenderSize);

    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(attachment)
    };

    let fullscreen_pass = {
        let mut pass =
            DtnAllInOneFullscreenPass::new(FRAGMENT_WGSL, wgpu::TextureFormat::Rgba8Unorm)?;
        pass.label = Some("Address Mode".into());
        pass.render_size.connect(render_size);
        pass.color_attachment.connect(color_attachment);
        pass.input_pin("t_diffuse")?.connect(image)?;
        pass.input_pin("s_diffuse")?.connect(sampler)?;
        graph.add_node(pass)
    };

    graph.set_output(fullscreen_pass);

    Ok(Box::new(graph))
}

const FRAGMENT_WGSL: &str = r"
@group(0) @binding(0) var t_diffuse: texture_2d<f32>;
@group(0) @binding(1) var s_diffuse: sampler;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return textureSample(t_diffuse, s_diffuse, uv * 2.0 - 0.5);
}
";
