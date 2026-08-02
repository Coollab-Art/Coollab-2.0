use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::{
    BindGroupLayouts, convert_depth_to_image, initial_color_attachment,
    initial_depth_stencil_attachment, reflect_bind_group_layouts, side_by_side,
};
use runtime::operations::prelude::{DtyImageSize, TextureSampling};
use runtime::operations::{
    prelude::{
        DtyIndexBuffer, DtyRenderPipeline, DtyVertexBuffer, DtyVertexBufferLayout, ShaderStage,
    },
    wgpu,
};
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut ctx = IrConstructionCtx::default();
    let mut graph = IrnGraph::new();

    let render_size = square_render_size(&mut graph); // Square size so we can easily fit the four images side-by-side
    let cube_mesh = cube_mesh(&mut graph);
    let gbuffer_pipeline = gbuffer_pipeline(&mut graph, cube_mesh.vertex_buffer_layout);
    let gbuffer_pass = gbuffer_pass(&mut graph, render_size, &cube_mesh, gbuffer_pipeline);
    let mut lighting_pipeline = lighting_pipeline(&mut graph)?;
    let lighting_pass = lighting_pass(
        &mut graph,
        render_size,
        &mut lighting_pipeline,
        &gbuffer_pass,
    )?;

    let depth_vis = {
        let mut depth_vis = convert_depth_to_image()?;
        depth_vis
            .input_pin("depth")?
            .connect(gbuffer_pass.output_pin_named("depth")?)?;
        graph.add_node(depth_vis)
    };

    let side_by_side = {
        // TODO side_by_side should be able to take the list of producers, instead of just the count and then the caller having to know their name
        let mut side_by_side = side_by_side(&mut ctx, 4)?;
        side_by_side
            .input_pin("image_0")?
            .connect(lighting_pass.output_pin_named("color")?)?;
        side_by_side
            .input_pin("image_1")?
            .connect(gbuffer_pass.output_pin_named("albedo")?)?;
        side_by_side
            .input_pin("image_2")?
            .connect(gbuffer_pass.output_pin_named("normal")?)?;
        side_by_side
            .input_pin("image_3")?
            .connect(depth_vis.output_pin()?)?;
        graph.add_node(side_by_side)
    };

    graph.set_output(side_by_side.output_pin()?);
    Ok(ctx.finish(graph))
}

fn square_render_size(graph: &mut IrnGraph) -> NodeRef<DtyImageSize> {
    let mut render_size_pin: InputPin<DtyImageSize> = InputPin::new("render_size"); // TODO should not create pins manually. Probably this whole IrnRenderSizeExpression needs a review
    render_size_pin.connect(graph.add_node(IrnRenderSize));
    graph.add_node(IrnRenderSizeExpression {
        label: Some("Square (height x height)".into()),
        render_size: IrRenderSize {
            width: Some("$HEIGHT".to_string()),
            height: Some("$HEIGHT".to_string()),
            render_size: Some(render_size_pin), // TODO why is the linter so confused ?
            variables: vec![],
        },
    })
}

struct Mesh {
    vertex_buffer: NodeRef<DtyVertexBuffer>,
    vertex_buffer_layout: NodeRef<DtyVertexBufferLayout>,
    index_buffer: NodeRef<DtyIndexBuffer>,
    index_count: u32,
}

fn cube_mesh(graph: &mut IrnGraph) -> Mesh {
    // Each vertex is structured as: [X, Y, Z,  Nx, Ny, Nz]
    let vertices = vec![
        // Front face (+Z)
        -0.5, -0.5, 0.5, 0.0, 0.0, 1.0, //
        0.5, -0.5, 0.5, 0.0, 0.0, 1.0, //
        0.5, 0.5, 0.5, 0.0, 0.0, 1.0, //
        -0.5, 0.5, 0.5, 0.0, 0.0, 1.0, //
        // Back face (-Z)
        0.5, -0.5, -0.5, 0.0, 0.0, -1.0, //
        -0.5, -0.5, -0.5, 0.0, 0.0, -1.0, //
        -0.5, 0.5, -0.5, 0.0, 0.0, -1.0, //
        0.5, 0.5, -0.5, 0.0, 0.0, -1.0, //
        // Right face (+X)
        0.5, -0.5, 0.5, 1.0, 0.0, 0.0, //
        0.5, -0.5, -0.5, 1.0, 0.0, 0.0, //
        0.5, 0.5, -0.5, 1.0, 0.0, 0.0, //
        0.5, 0.5, 0.5, 1.0, 0.0, 0.0, //
        // Left face (-X)
        -0.5, -0.5, -0.5, -1.0, 0.0, 0.0, //
        -0.5, -0.5, 0.5, -1.0, 0.0, 0.0, //
        -0.5, 0.5, 0.5, -1.0, 0.0, 0.0, //
        -0.5, 0.5, -0.5, -1.0, 0.0, 0.0, //
        // Top face (+Y)
        -0.5, 0.5, 0.5, 0.0, 1.0, 0.0, //
        0.5, 0.5, 0.5, 0.0, 1.0, 0.0, //
        0.5, 0.5, -0.5, 0.0, 1.0, 0.0, //
        -0.5, 0.5, -0.5, 0.0, 1.0, 0.0, //
        // Bottom face (-Y)
        -0.5, -0.5, -0.5, 0.0, -1.0, 0.0, //
        0.5, -0.5, -0.5, 0.0, -1.0, 0.0, //
        0.5, -0.5, 0.5, 0.0, -1.0, 0.0, //
        -0.5, -0.5, 0.5, 0.0, -1.0, 0.0, //
    ];

    let indices = vec![
        0, 1, 2, 2, 3, 0, // Front face
        4, 5, 6, 6, 7, 4, // Back face
        8, 9, 10, 10, 11, 8, // Right face
        12, 13, 14, 14, 15, 12, // Left face
        16, 17, 18, 18, 19, 16, // Top face
        20, 21, 22, 22, 23, 20, // Bottom face
    ];

    let vertex_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        6 * 4, // array_stride: 6 floats (X,Y,Z, Nx,Ny,Nz) * 4 bytes each
        wgpu::VertexStepMode::Vertex,
        vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
        ],
    ));
    let vertex_buffer = {
        let mut vertex_buffer = IrnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };

    let index_count = indices.len() as u32;
    let index_buffer = {
        let mut index_buffer = IrnIndexBuffer::new();
        index_buffer.data = indices;
        graph.add_node(index_buffer)
    };

    Mesh {
        vertex_buffer,
        vertex_buffer_layout,
        index_buffer,
        index_count,
    }
}

fn gbuffer_pipeline(
    graph: &mut IrnGraph,
    vertex_buffer_layout: NodeRef<DtyVertexBufferLayout>,
) -> NodeRef<DtyRenderPipeline> {
    let vertex_shader = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./gbuffer_vertex.wgsl"),
        ShaderStage::Vertex,
    ));
    let fragment_shader = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./gbuffer_fragment.wgsl"),
        ShaderStage::Fragment,
    ));

    let mut pipeline = IrnRenderPipeline::new();
    pipeline.color_targets = vec![
        wgpu::TextureFormat::Rgba8Unorm.into(),
        wgpu::TextureFormat::Rgba8Unorm.into(),
    ];
    pipeline.depth_stencil_state = Some(default_depth_stencil_state(
        wgpu::TextureFormat::Depth32Float,
    ));
    pipeline.vertex_shader.connect(vertex_shader);
    pipeline.fragment_shader.connect(fragment_shader);
    pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
    graph.add_node(pipeline)
}

fn gbuffer_pass(
    graph: &mut IrnGraph,
    render_size: NodeRef<DtyImageSize>,
    cube_mesh: &Mesh,
    gbuffer_pipeline: NodeRef<DtyRenderPipeline>,
) -> NodeHandle {
    let depth_stencil_attachment =
        initial_depth_stencil_attachment(graph, render_size, wgpu::TextureFormat::Depth32Float);

    let albedo_color_attachment = initial_color_attachment(
        graph,
        render_size,
        wgpu::TextureFormat::Rgba8Unorm,
        ColorValue::new(0.0, 0.0, 0.0, 0.0), // TODO make a pass to use that color constructor everywhere. Maybe name it srgb_straight?
    );

    let normal_color_attachment = initial_color_attachment(
        graph,
        render_size,
        wgpu::TextureFormat::Rgba8Unorm,
        ColorValue::new(0.0, 0.0, 0.0, 0.0),
    );

    let mut render_pass = IrnRenderPass::new();
    render_pass.label = Some("G-Buffer Pass".into());
    render_pass.pipeline.connect(gbuffer_pipeline);
    render_pass.render_size.connect(render_size);
    render_pass.set_depth_stencil_attachment(depth_stencil_attachment);
    render_pass.add_color_attachment("albedo", albedo_color_attachment);
    render_pass.add_color_attachment("normal", normal_color_attachment);
    render_pass.add_vertex_buffer(cube_mesh.vertex_buffer);
    render_pass.set_index_buffer(cube_mesh.index_buffer);
    render_pass
        .vertex_end
        .connect(graph.add_node(IrnConstant::new(UintValue(cube_mesh.index_count))));

    graph.add_node(render_pass)

    // TODO naming is weird: what is the connection between NodeRef<DtyX> and IrNode and NodeHandle ? Why doesn't NodeRef have the Ir prefix ? Shouldn't NodeRef be SingleOutputNode ? Or OutputPinRef ? Maybe it's time to more strongly type the nodes we return from functions, to avoid having to return an abstract IrNode most of the time?
}

struct LightingPipeline {
    pipeline: NodeRef<DtyRenderPipeline>,
    bind_group_layouts: BindGroupLayouts,
}

fn lighting_pipeline(graph: &mut IrnGraph) -> Result<LightingPipeline> {
    const VERTEX_WGSL: &str = include_str!("./lighting_vertex.wgsl");
    const FRAGMENT_WGSL: &str = include_str!("./lighting_fragment.wgsl");
    let parsed_vertex = naga::front::wgsl::parse_str(VERTEX_WGSL).unwrap();
    let parsed_fragment = naga::front::wgsl::parse_str(FRAGMENT_WGSL).unwrap();

    let bind_group_layouts = BindGroupLayouts::add_to_graph(
        graph,
        reflect_bind_group_layouts(&[
            (&parsed_vertex, wgpu::ShaderStages::VERTEX),
            (&parsed_fragment, wgpu::ShaderStages::FRAGMENT),
        ])?,
        "Lighting Pass",
    );

    let vertex_shader = graph.add_node(IrnShaderModule::wgsl(VERTEX_WGSL, ShaderStage::Vertex));
    let fragment_shader =
        graph.add_node(IrnShaderModule::wgsl(FRAGMENT_WGSL, ShaderStage::Fragment));

    let mut pipeline = IrnRenderPipeline::new();
    pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
    pipeline.vertex_shader.connect(vertex_shader);
    pipeline.fragment_shader.connect(fragment_shader);
    bind_group_layouts.connect_to_pipeline(&mut pipeline);
    Ok(LightingPipeline {
        pipeline: graph.add_node(pipeline),
        bind_group_layouts,
    })
}

fn lighting_pass(
    graph: &mut IrnGraph,
    render_size: NodeRef<DtyImageSize>,
    lighting_pipeline: &mut LightingPipeline,
    gbuffer_pass: &NodeHandle,
) -> Result<NodeHandle> {
    let sampler = graph.add_node(IrNode::Constant(ConstantSource {
        value: TextureSampling::Bilinear.to_value(), // The final pass resolves the G-buffer 1:1, so it never minifies and has no use for the mip chain.
    }));

    let color_attachment_final = initial_color_attachment(
        graph,
        render_size,
        wgpu::TextureFormat::Rgba8Unorm,
        ColorValue::new(0.0, 0.0, 0.0, 0.0),
    );

    let lighting_bind_group = lighting_pipeline.bind_group_layouts.build_bind_group(
        graph,
        0,
        Some("Lighting Pass Bind Group".into()),
        vec![
            (
                "albedo_texture".to_owned(),
                gbuffer_pass.output_pin_named("albedo")?, // TODO shouldn't we unwrap those instead of having the function return Result ? Because we know these can't fail (some reasoning whether we ar ein tests or in production code btw)
            ),
            (
                "normal_texture".to_owned(),
                gbuffer_pass.output_pin_named("normal")?,
            ),
            ("samp".to_owned(), sampler.output_pin()?), // TODO we just pass an enum for the sampler ? SHouldn't we have an actual DtySampler ?
        ],
    )?;
    lighting_pipeline
        .bind_group_layouts
        .verify_all_bind_groups_created()?;

    let mut lighting_pass = IrnRenderPass::new();
    lighting_pass.label = Some("Lighting Pass".into());
    lighting_pass.add_bind_group(0, lighting_bind_group);
    lighting_pass.pipeline.connect(lighting_pipeline.pipeline);
    lighting_pass.render_size.connect(render_size);
    lighting_pass
        .vertex_end
        .connect(graph.add_node(IrnConstant::new(UintValue(3)))); // Bufferless fullscreen triangle
    lighting_pass.add_color_attachment("color", color_attachment_final);
    Ok(graph.add_node(lighting_pass))
}

// TODO rename file to gbuffer.rs
// TODO apply the cleanups to all tests : same naming (vertex_shader, etc), same splitting. And maybe learn some guidelines from that ?
