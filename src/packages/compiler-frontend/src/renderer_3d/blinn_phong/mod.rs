use crate::bind_group_layouts::BindGroupLayouts;
use crate::glsl::{reflect_bind_group_layouts, reflect_ubo_layout};
use crate::renderer_3d::model_parsing::MeshData;
use crate::{DtnInitialColorAttachment, DtnInitialDepthStencilAttachment};
use compiler_backend::ir::{
    DataGraph, DataNode, DtnColorAttachment, DtnConstant, DtnDepthStencilAttachment,
    DtnIndexBuffer, DtnRenderPass, DtnRenderPipeline, DtnShaderModule, DtnUniformBuffer,
    DtnVertexBuffer, DtnVertexBufferLayout, IntoOutputPin, OutputPin, OutputPins,
    default_depth_stencil_state,
};
use runtime::operations::prelude::{
    DtyColorAttachment, DtyDepthStencilAttachment, DtyImage, DtyImageSize, DtyMat4, DtyVec3,
    ShaderStage,
};
use runtime::operations::wgpu;
use utils::Result;
use values::prelude::{ColorValue, UintValue};

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// One forward-shaded pass per mesh, each loading the previous pass's color and
/// depth, returning the final image.
pub fn compile_renderer(
    meshes: &[MeshData],
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    view_proj: OutputPin<DtyMat4>,
    eye_pos: OutputPin<DtyVec3>,
) -> Result<OutputPin<DtyImage>> {
    if meshes.is_empty() {
        return Err("the model has no mesh to render".into());
    }

    let vertex_shader_source = include_str!("./vertex.wgsl");
    let fragment_shader_source = include_str!("./fragment.wgsl");
    let parsed_vertex = naga::front::wgsl::parse_str(vertex_shader_source)
        .map_err(|error| format!("the Blinn-Phong vertex shader does not compile: {error}"))?;
    let parsed_fragment = naga::front::wgsl::parse_str(fragment_shader_source)
        .map_err(|error| format!("the Blinn-Phong fragment shader does not compile: {error}"))?;

    let mut layouts = BindGroupLayouts::add_to_graph(
        graph,
        reflect_bind_group_layouts(&[
            (&parsed_vertex, wgpu::ShaderStages::VERTEX),
            (&parsed_fragment, wgpu::ShaderStages::FRAGMENT),
        ])?,
        "BlinnPhong",
    );

    let vertex_shader = graph.add_node({
        let mut shader = DtnShaderModule::wgsl(vertex_shader_source, ShaderStage::Vertex);
        shader.label = Some("BlinnPhong".into());
        shader
    });
    let fragment_shader = graph.add_node({
        let mut shader = DtnShaderModule::wgsl(fragment_shader_source, ShaderStage::Fragment);
        shader.label = Some("BlinnPhong".into());
        shader
    });

    let position_layout = graph.add_node(vec3_vertex_buffer_layout("Position", 0));
    let normal_layout = graph.add_node(vec3_vertex_buffer_layout("Normal", 1));

    let camera_uniform_buffer = {
        let mut uniform_buffer =
            DtnUniformBuffer::new(reflect_ubo_layout(&parsed_vertex, "Camera")?);
        uniform_buffer.label = Some("Camera UBO".into());
        uniform_buffer.input_pin("view_proj")?.connect(view_proj)?;
        uniform_buffer.input_pin("eye_pos")?.connect(eye_pos)?;
        graph.add_node(uniform_buffer)
    };

    let camera_bind_group = layouts.build_bind_group(
        graph,
        0,
        Some("Camera".into()),
        vec![("camera".to_owned(), camera_uniform_buffer.into_output_pin())],
    )?;

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.label = Some("BlinnPhong".into());
        pipeline.vertex_shader.connect(vertex_shader);
        pipeline.fragment_shader.connect(fragment_shader);
        pipeline.primitive = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            polygon_mode: wgpu::PolygonMode::Fill,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        };
        pipeline.depth_stencil_state = Some(wgpu::DepthStencilState {
            depth_write_enabled: Some(true),
            ..default_depth_stencil_state(DEPTH_FORMAT)
        });
        pipeline.color_targets.push(COLOR_FORMAT.into());
        pipeline.add_vertex_buffer_layout(position_layout);
        pipeline.add_vertex_buffer_layout(normal_layout);
        layouts.connect_to_pipeline(&mut pipeline);
        graph.add_node(pipeline)
    };

    let mut previous_pass: Option<OutputPins> = None;
    for (i, mesh) in meshes.iter().enumerate() {
        let mut pass = DtnRenderPass::new();
        pass.label = Some(format!("BlinnPhong {i}"));
        pass.pipeline.connect(pipeline);
        pass.render_size.connect(render_size);
        pass.add_bind_group(camera_bind_group);

        match &previous_pass {
            Some(previous) => {
                let mut color = DtnColorAttachment::new();
                color.image.connect(previous.output_pin_named("out")?)?;
                pass.add_color_attachment("out", graph.add_node(color));
                let mut depth = DtnDepthStencilAttachment::new();
                depth.depth.connect(previous.output_pin_named("depth")?)?;
                pass.set_depth_stencil_attachment(graph.add_node(depth));
            }
            None => {
                pass.add_color_attachment(
                    "out",
                    initial_color_attachment(graph, render_size, DARK_GREY),
                );
                pass.set_depth_stencil_attachment(initial_depth_attachment(graph, render_size));
            }
        }

        pass.add_vertex_buffer(graph.add_node(vertex_buffer("Position", &mesh.positions)));
        pass.add_vertex_buffer(graph.add_node(vertex_buffer("Normal", &mesh.normals)));
        if let Some(indices) = &mesh.indices {
            let mut index_buffer = DtnIndexBuffer::new();
            index_buffer.data = indices.clone();
            pass.set_index_buffer(graph.add_node(index_buffer));
        }
        pass.vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(mesh.element_count))));

        previous_pass = Some(graph.add_node(pass));
    }

    layouts.verify_all_bind_groups_created()?;
    // The loop ran at least once: `meshes` was checked non-empty above.
    previous_pass
        .ok_or("no render pass was built")?
        .output_pin_named("out")?
        .try_typed::<DtyImage>()
}

const DARK_GREY: ColorValue = ColorValue {
    r: 0.1,
    g: 0.1,
    b: 0.1,
    a: 1.0,
};

fn vec3_vertex_buffer_layout(name: &str, shader_location: u32) -> DtnVertexBufferLayout {
    let mut layout = DtnVertexBufferLayout::new(
        (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            offset: 0,
            shader_location,
            format: wgpu::VertexFormat::Float32x3,
        }],
    );
    layout.label = Some(name.to_owned());
    layout
}

fn vertex_buffer(name: &str, data: &[f32]) -> DtnVertexBuffer {
    let mut buffer = DtnVertexBuffer::new();
    buffer.label = Some(name.to_owned());
    buffer.data = data.to_vec();
    buffer
}

fn initial_color_attachment(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    clear_color: ColorValue,
) -> OutputPin<DtyColorAttachment> {
    let mut attachment = DtnInitialColorAttachment::new(COLOR_FORMAT);
    attachment.size.connect(render_size);
    attachment
        .clear_color
        .connect(graph.add_node(DtnConstant::new(clear_color)));
    graph.add_node(attachment)
}

fn initial_depth_attachment(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
) -> OutputPin<DtyDepthStencilAttachment> {
    let mut attachment = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
    attachment.size.connect(render_size);
    graph.add_node(attachment)
}
