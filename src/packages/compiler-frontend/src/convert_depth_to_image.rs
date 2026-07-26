use compiler_backend::ir::*;
use runtime::operations::prelude::{DtyDepth, ShaderStage};
use runtime::operations::wgpu;
use utils::Result;
use values::prelude::UintValue;

/// A helper node that visualizes a depth texture as a grayscale color image, so
/// depth can be inspected / snapshot-tested / fed into an image consumer (a depth
/// texture can't be one directly - it is not filterable-float and can't go
/// through the ISF sampling path `side_by_side` uses). Returns a blackbox node
/// with a single `"depth"` input pin and one image output.
pub fn convert_depth_to_image() -> Result<IrNode> {
    let mut graph = IrnGraph::new();

    let depth = graph.add_boundary_input::<DtyDepth>("depth");
    let depth_size = graph.add_node(IrnImageSize::new(depth));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        FULLSCREEN_VERTEX,
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(IrnShaderModule::wgsl(
        DEPTH_VIS_FRAGMENT,
        ShaderStage::Fragment,
    ));

    let layout = graph.add_node(IrnBindGroupLayout {
        label: Some("Depth Visualization Layout".into()),
        layout: BindGroupLayout {
            entries: vec![BindGroupLayoutEntry {
                name: "depth_texture".into(),
                entry: wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            }],
        },
    });

    let pipeline = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_bind_group_layout(0, layout.output_pin());
        graph.add_node(pipeline)
    };

    let bind_group = {
        let mut bind_group = IrnBindGroup::new();
        bind_group.layout.connect(layout);
        bind_group.add_entry("depth_texture", depth);
        graph.add_node(bind_group)
    };

    let init_image = {
        let mut init_image = IrnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
        init_image.input_pins.size.connect(depth_size);
        graph.add_node(init_image)
    };

    let color_attachment = {
        let mut color_attachment = IrnColorAttachment::new();
        color_attachment.input_pins.image.connect(init_image);
        graph.add_node(color_attachment)
    };

    let render_pass = {
        let mut render_pass = IrnRenderPass::new();
        render_pass.label = Some("Depth Visualization".into());
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(depth_size);
        // Bufferless fullscreen triangle.
        render_pass
            .vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(3))));
        render_pass.add_bind_group(0, bind_group);
        render_pass.add_color_attachment("color", color_attachment);
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);
    Ok(graph.into_node())
}

const FULLSCREEN_VERTEX: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
};

@vertex
fn main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(1 - i32(in_vertex_index)) * 4.0;
    let y = f32(i32(in_vertex_index & 1u) * 2 - 1) * 4.0;
    out.clip_position = vec4f(x, y, 0.0, 1.0);
    return out;
}
";

const DEPTH_VIS_FRAGMENT: &str = r"
@group(0) @binding(0) var depth_texture: texture_depth_2d;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let depth = textureLoad(depth_texture, vec2<i32>(position.xy), 0);
    return vec4f(vec3f(depth), 1.0);
}
";
