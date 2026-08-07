use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler_backend::ir::*;
use compiler_frontend::{DtnFullscreenPass, DtnInitialColorAttachment};
use runtime::operations::{
    prelude::{DtySamplerAddressMode, MipmapMode, SamplerAddressMode, SamplerFilter},
    wgpu,
};
use values::prelude::*;
use variables::prelude::*;

/// Samples outside `[0, 1]` (the fullscreen `uv` remapped to `[-0.5, 1.5]`) so
/// the sampler's address mode decides what the out-of-range area shows.
const FRAGMENT_WGSL: &str = r"
@group(0) @binding(0) var t_diffuse: texture_2d<f32>;
@group(0) @binding(1) var s_diffuse: sampler;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return textureSample(t_diffuse, s_diffuse, uv * 2.0 - 0.5);
}
";

pub fn test() -> Result<Ir> {
    let mut graph = IrGraph::new();

    let address_mode_id = VariableId("address_mode".to_owned());
    graph.ctx_mut().register_variable(
        address_mode_id.clone(),
        NamedVariable {
            name: "address_mode".to_owned(),
            value: SamplerAddressMode::Clamp.into(),
        },
    );

    let image = {
        let mut load = DtnLoadImage::new();
        load.path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(load)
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
        sampler.set_address_mode(
            graph.add_node(DtnVariable::<DtySamplerAddressMode>::new(address_mode_id)),
        );
        graph.add_node(sampler)
    };

    let render_size = graph.add_node(DtnRenderSize);
    let render_pass = {
        let mut pass = DtnFullscreenPass::new(FRAGMENT_WGSL, wgpu::TextureFormat::Rgba8Unorm)?;
        pass.label = Some("Address Mode".into());
        pass.render_size.connect(render_size);
        let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        pass.color_attachment.connect(graph.add_node(attachment)?);
        pass.input_pin("t_diffuse")?.connect(image)?;
        pass.input_pin("s_diffuse")?.connect(sampler)?;
        graph.add_node(pass)?
    };
    graph.set_output(render_pass);

    Ok(Ir::from_graph(graph))
}
