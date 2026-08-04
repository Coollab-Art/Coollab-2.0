use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::{
    DtnDepthToImage, DtnFullscreenPass, initial_color_attachment,
    DtnSideBySide, initial_depth_stencil_attachment, square_render_size,
};
use runtime::operations::prelude::{DtyImage, DtyImageSize, MipmapMode, SamplerFilter};
use runtime::operations::{
    prelude::{
        DtyIndexBuffer, DtyRenderPipeline, DtyVertexBuffer, DtyVertexBufferLayout, ShaderStage,
    },
    wgpu,
};
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut graph = IrGraph::new();

    let render_size = square_render_size(&mut graph); // Square size so we can easily fit the four images side-by-side
    let cube_mesh = cube_mesh(&mut graph);
    let gbuffer_pipeline = gbuffer_pipeline(&mut graph, cube_mesh.vertex_buffer_layout);
    let gbuffer_pass = gbuffer_pass(&mut graph, render_size, &cube_mesh, gbuffer_pipeline);
    let lighting_pass = lighting_pass(&mut graph, render_size, &gbuffer_pass)?;

    let depth_vis = {
        let mut depth_vis = DtnDepthToImage::new();
        depth_vis
            .depth
            .connect(gbuffer_pass.output_pin_named("depth")?)?;
        depth_vis.expand_into(&mut graph)?
    };

    let side_by_side = {
        let mut side_by_side = DtnSideBySide::new();
        side_by_side.add_image(lighting_pass);
        side_by_side.add_image(gbuffer_pass.output_pin_named("albedo")?)?;
        side_by_side.add_image(gbuffer_pass.output_pin_named("normal")?)?;
        side_by_side.add_image(depth_vis);
        side_by_side.expand_into(&mut graph)?
    };
    graph.set_output(side_by_side);
    Ok(Ir::from_graph(graph))
}

struct Mesh {
    vertex_buffer: NodeRef<DtyVertexBuffer>,
    vertex_buffer_layout: NodeRef<DtyVertexBufferLayout>,
    index_buffer: NodeRef<DtyIndexBuffer>,
    index_count: u32,
}

fn cube_mesh(graph: &mut IrGraph) -> Mesh {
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

    let vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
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
        let mut vertex_buffer = DtnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };

    let index_count = indices.len() as u32;
    let index_buffer = {
        let mut index_buffer = DtnIndexBuffer::new();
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
    graph: &mut IrGraph,
    vertex_buffer_layout: NodeRef<DtyVertexBufferLayout>,
) -> NodeRef<DtyRenderPipeline> {
    let vertex_shader = graph.add_node(DtnShaderModule::wgsl(
        include_str!("./gbuffer_vertex.wgsl"),
        ShaderStage::Vertex,
    ));
    let fragment_shader = graph.add_node(DtnShaderModule::wgsl(
        include_str!("./gbuffer_fragment.wgsl"),
        ShaderStage::Fragment,
    ));

    let mut pipeline = DtnRenderPipeline::new();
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
    graph: &mut IrGraph,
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
        ColorValue::new(0.0, 0.0, 0.0, 0.0),
    );

    let normal_color_attachment = initial_color_attachment(
        graph,
        render_size,
        wgpu::TextureFormat::Rgba8Unorm,
        ColorValue::new(0.0, 0.0, 0.0, 0.0),
    );

    let mut render_pass = DtnRenderPass::new();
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
        .connect(graph.add_node_constant(UintValue(cube_mesh.index_count)));

    graph.add_node(render_pass)

    // TODO should helper functions like side_by_side really take the graph as param just the add their node to the graph ? Maybe yes if it allows them to more strongly type they node/pin they return ?
    // TODO naming is weird: what is the connection between NodeRef<DtyX> and IrNode and NodeHandle ? Why doesn't NodeRef have the Ir prefix ? Shouldn't NodeRef be SingleOutputNode ? Or OutputPinRef ? Maybe it's time to more strongly type the nodes we return from functions, to avoid having to return an abstract IrNode most of the time? Eg side_byside returns a OutputPin<TypedAtConstruction> instead of an Image
}

fn lighting_pass(
    graph: &mut IrGraph,
    render_size: NodeRef<DtyImageSize>,
    gbuffer_pass: &NodeHandle,
) -> Result<OutputPin<DtyImage>> {
    // The final pass resolves the G-buffer 1:1, so it never minifies and has no use for the mip chain.
    let sampler = {
        let mut sampler = DtnSampler::new();
        let linear = graph.add_node_constant(SamplerFilter::Linear);
        sampler.input_pins.magnification.connect(linear);
        sampler.input_pins.minification.connect(linear);
        sampler
            .input_pins
            .mipmap_mode
            .connect(graph.add_node_constant(MipmapMode::Off));
        graph.add_node(sampler)
    };

    let mut pass = DtnFullscreenPass::new(
        include_str!("./lighting_fragment.wgsl"),
        wgpu::TextureFormat::Rgba8Unorm,
    )?;
    pass.label = Some("Lighting Pass".into());
    pass.render_size.connect(render_size);
    pass.color_attachment.connect(initial_color_attachment(
        graph,
        render_size,
        wgpu::TextureFormat::Rgba8Unorm,
        ColorValue::new(0.0, 0.0, 0.0, 0.0),
    ));
    pass.input_pin("albedo_texture")?
        .connect(gbuffer_pass.output_pin_named("albedo")?)?;
    pass.input_pin("normal_texture")?
        .connect(gbuffer_pass.output_pin_named("normal")?)?;
    pass.input_pin("samp")?.connect(sampler)?;
    Ok(pass.expand_into(graph)?)
}

// TODO apply the cleanups to all tests : same naming (vertex_shader, etc), same splitting. And maybe learn some guidelines from that ?
