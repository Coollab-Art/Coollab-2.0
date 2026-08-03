use crate::initial_color_attachment::initial_color_attachment;
use crate::initial_depth_stencil_attachment::initial_depth_stencil_attachment;
use crate::renderer_3d::model_parsing::MeshData;
use compiler_backend::ir::{
    IntoIrNode, IrNode, IrnConstant, IrnGraph, IrnRenderPass, IrnRenderPipeline, IrnShaderModule,
    IrnVertexBufferLayout, NodeHandle, NodeRef, default_depth_stencil_state,
};
use runtime::operations::prelude::{DtyImageSize, ShaderStage};
use runtime::operations::wgpu;
use values::prelude::{ColorValue, UintValue};

pub fn compile_renderer(
    meshes: &[MeshData],
    graph: &mut IrnGraph,
    render_size: NodeRef<DtyImageSize>,
) -> Result<IrNode, String> {
    // 1. Shaders
    let wgsl_vs = r#"
        struct VertexInput {
            @location(0) position: vec3<f32>,
            @location(1) normal: vec3<f32>,
        };

        struct VertexOutput {
            @builtin(position) clip_position: vec4<f32>,
            @location(0) normal: vec3<f32>,
        };

        @vertex
        fn main(model: VertexInput) -> VertexOutput {
            var out: VertexOutput;
            let scaled = model.position * 0.5;
            // wgpu clips z outside [0, 1], so shift the model into that range.
            out.clip_position = vec4<f32>(scaled.xy, scaled.z + 0.5, 1.0);
            out.normal = model.normal;
            return out;
        }
    "#;

    let wgsl_fs = r#"
        struct VertexOutput {
            @builtin(position) clip_position: vec4<f32>,
            @location(0) normal: vec3<f32>,
        };

        @fragment
        fn main(in: VertexOutput) -> @location(0) vec4<f32> {
            let n = normalize(in.normal);
            let light_dir = normalize(vec3<f32>(1.0, 1.0, 1.0));
            
            let diff = max(dot(n, light_dir), 0.0);
            
            // Hardcoded cyan material
            let color = vec3<f32>(0.0, 1.0, 1.0);
            let ambient = 0.2;
            
            return vec4<f32>(color * (diff + ambient), 1.0);
        }
    "#;

    let vs = graph.add_node({
        let mut n = IrnShaderModule::wgsl(wgsl_vs, ShaderStage::Vertex);
        n.label = Some("BlinnPhong".into());
        n
    });
    let fs = graph.add_node({
        let mut n = IrnShaderModule::wgsl(wgsl_fs, ShaderStage::Fragment);
        n.label = Some("BlinnPhong".into());
        n
    });

    // 2. Vertex Layouts
    let vbo_layout = graph.add_node({
        let mut l = IrnVertexBufferLayout::new(
            (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
            wgpu::VertexStepMode::Vertex,
            vec![wgpu::VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: wgpu::VertexFormat::Float32x3,
            }],
        );
        l.label = Some("Position".into());
        l
    });

    let nbo_layout = graph.add_node({
        let mut l = IrnVertexBufferLayout::new(
            (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
            wgpu::VertexStepMode::Vertex,
            vec![wgpu::VertexAttribute {
                offset: 0,
                shader_location: 1, // matches @location(1)
                format: wgpu::VertexFormat::Float32x3,
            }],
        );
        l.label = Some("Normal".into());
        l
    });

    // 3. Render Pipeline
    let pipeline_node = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.label = Some("BlinnPhong".into());
        pipeline.vertex_shader.connect(vs.output_pin());
        pipeline.fragment_shader.connect(fs.output_pin());
        pipeline.primitive = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            polygon_mode: wgpu::PolygonMode::Fill,
            // Cull backfaces
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        };
        pipeline.depth_stencil_state = Some(wgpu::DepthStencilState {
            depth_write_enabled: Some(true),
            ..default_depth_stencil_state(wgpu::TextureFormat::Depth32Float)
        });
        pipeline.color_targets.push(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        pipeline.add_vertex_buffer_layout(vbo_layout.output_pin());
        pipeline.add_vertex_buffer_layout(nbo_layout.output_pin());
        graph.add_node(pipeline)
    };

    // 4. Render Passes
    if meshes.is_empty() {
        return Err("Model has no meshes".into());
    }

    let mut current_pass: Option<NodeHandle> = None;
    let mut last_pass = None;

    for (i, mesh) in meshes.iter().enumerate() {
        let is_last = i == meshes.len() - 1;

        let mut pass = IrnRenderPass::new();
        pass.label = Some(format!("BlinnPhong {i}"));
        pass.pipeline.connect(pipeline_node.output_pin());
        pass.render_size.connect(render_size);

        let color_attachment = if let Some(prev) = &current_pass {
            let mut attachment = compiler_backend::ir::IrnColorAttachment::new();
            attachment
                .input_pins
                .image
                .connect(prev.output_pin_named("out").unwrap())
                .unwrap();
            graph.add_node(attachment)
        } else {
            initial_color_attachment(
                graph,
                render_size,
                wgpu::TextureFormat::Rgba8Unorm,
                ColorValue {
                    r: 0.1,
                    g: 0.1,
                    b: 0.1,
                    a: 1.0,
                },
            )
        };
        pass.add_color_attachment("out", color_attachment);

        let depth_attachment = if let Some(prev) = &current_pass {
            let mut attachment = compiler_backend::ir::IrnDepthStencilAttachment::new();
            attachment
                .input_pins
                .depth
                .connect(prev.output_pin_named("depth").unwrap())
                .unwrap();
            graph.add_node(attachment)
        } else {
            initial_depth_stencil_attachment(graph, render_size, wgpu::TextureFormat::Depth32Float)
        };
        pass.set_depth_stencil_attachment(depth_attachment);

        pass.add_vertex_buffer(mesh.positions.output_pin());
        pass.add_vertex_buffer(mesh.normals.output_pin());
        if let Some(ibo) = mesh.indices {
            pass.set_index_buffer(ibo.output_pin());
        }

        let count_node = graph.add_node(IrnConstant::new(UintValue(mesh.vertex_count)));
        pass.vertex_end.connect(count_node.output_pin());

        if is_last {
            last_pass = Some(pass);
        } else {
            current_pass = Some(graph.add_node(pass));
        }
    }

    Ok(last_pass.unwrap().into_node())
}
