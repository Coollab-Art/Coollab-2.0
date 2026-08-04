use crate::Result;
use crate::irgraph_tests::horizontal_pattern;
use compiler_backend::ir::*;
use compiler_frontend::{CfnFullscreenPass, initial_color_attachment};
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
    let mut ctx = IrConstructionCtx::default();
    let mut graph = IrnGraph::new();

    let address_mode_id = VariableId("address_mode".to_owned());
    ctx.register_variable(
        address_mode_id.clone(),
        NamedVariable {
            name: "address_mode".to_owned(),
            value: SamplerAddressMode::Clamp.into(),
        },
    );

    let image = {
        let mut load = IrnLoadImage::new();
        load.input_pins
            .path
            .connect(graph.add_node_constant(PathValue::new(horizontal_pattern())));
        graph.add_node(load)
    };

    let sampler = {
        let mut sampler = IrnSampler::new();
        let linear = graph.add_node_constant(SamplerFilter::Linear);
        sampler.input_pins.magnification.connect(linear);
        sampler.input_pins.minification.connect(linear);
        // The pass minifies the pattern ~2x, so read the mip chain.
        sampler
            .input_pins
            .mipmap_mode
            .connect(graph.add_node_constant(MipmapMode::Linear));
        sampler.set_address_mode(
            graph.add_node(IrnVariable::<DtySamplerAddressMode>::new(address_mode_id)),
        );
        graph.add_node(sampler)
    };

    let render_size = graph.add_node(IrnRenderSize);
    let render_pass = {
        let mut pass = CfnFullscreenPass::new(FRAGMENT_WGSL, wgpu::TextureFormat::Rgba8Unorm)?;
        pass.label = Some("Address Mode".into());
        pass.render_size.connect(render_size);
        pass.color_attachment.connect(initial_color_attachment(
            &mut graph,
            render_size,
            wgpu::TextureFormat::Rgba8Unorm,
            ColorValue::new(0.1, 0.1, 0.1, 1.0),
        ));
        pass.input_pin("t_diffuse")?.connect(image)?;
        pass.input_pin("s_diffuse")?.connect(sampler)?;
        pass.add_to_graph(&mut graph)?
    };
    graph.set_output(render_pass);

    Ok(ctx.finish(graph))
}
