use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{
    DtnDepthToImage, DtnFullscreenPass, DtnInitialColorAttachment,
    DtnInitialDepthStencilAttachment, DtnMeshPass, DtnSideBySide,
};
use compiler::image::DtnSquareRenderSize;
use compiler::ir::*;
use compiler::pin::*;
use runtime::operations::prelude::{DtyImage, DtyImageSize, MipmapMode, SamplerFilter};
use runtime::operations::wgpu;
use values::prelude::*;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.add_node(DtnSquareRenderSize::new()); // Square size so we can easily fit the four images side-by-side
    let gbuffer_pass = gbuffer_pass(&mut graph, render_size)?;
    let lighting_pass = lighting_pass(&mut graph, render_size, &gbuffer_pass)?;

    let depth_vis = {
        let mut depth_vis = DtnDepthToImage::new();
        depth_vis
            .depth
            .connect(gbuffer_pass.output_pin_named("depth")?)?;
        graph.add_node(depth_vis)
    };

    let side_by_side = {
        let mut side_by_side = DtnSideBySide::new();
        side_by_side.add_image(lighting_pass);
        side_by_side.add_image(gbuffer_pass.output_pin_named("albedo")?)?;
        side_by_side.add_image(gbuffer_pass.output_pin_named("normal")?)?;
        side_by_side.add_image(depth_vis);
        graph.add_node(side_by_side)
    };
    graph.set_output(side_by_side);
    Ok(Box::new(graph))
}

/// Position and normal interleaved, as `[X, Y, Z,  Nx, Ny, Nz]` per vertex.
fn cube_mesh() -> (Vec<f32>, Vec<u32>) {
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

    (vertices, indices)
}

fn gbuffer_pass(graph: &mut DataGraph, render_size: OutputPin<DtyImageSize>) -> Result<OutputPins> {
    let (vertices, indices) = cube_mesh();

    let depth_stencil_attachment = {
        let mut attachment = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
        attachment.size.connect(render_size);
        graph.add_node(attachment)
    };

    let cleared_color_attachment = |graph: &mut DataGraph| {
        let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 0.0))));
        graph.add_node(attachment)
    };
    let albedo_color_attachment = cleared_color_attachment(graph);
    let normal_color_attachment = cleared_color_attachment(graph);

    let mut pass = DtnMeshPass::new(
        include_str!("./gbuffer_vertex.wgsl"),
        include_str!("./gbuffer_fragment.wgsl"),
    )?;
    pass.label = Some("G-Buffer Pass".into());
    pass.render_size.connect(render_size);
    pass.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
    pass.set_depth_stencil_attachment(depth_stencil_attachment);
    pass.add_color_target(
        "albedo",
        wgpu::TextureFormat::Rgba8Unorm.into(),
        albedo_color_attachment,
    )?;
    pass.add_color_target(
        "normal",
        wgpu::TextureFormat::Rgba8Unorm.into(),
        normal_color_attachment,
    )?;
    pass.add_vertex_buffer(
        &["position", "normal"],
        wgpu::VertexStepMode::Vertex,
        vertices,
    )?;
    pass.indices = Some(indices);

    Ok(graph.add_node(pass))
}

fn lighting_pass(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    gbuffer_pass: &OutputPins,
) -> Result<OutputPin<DtyImage>> {
    // The final pass resolves the G-buffer 1:1, so it never minifies and has no use for the mip chain.
    let sampler = {
        let mut sampler = DtnSampler::new();
        let linear = graph.add_node(DtnConstant::new(SamplerFilter::Linear));
        sampler.magnification.connect(linear);
        sampler.minification.connect(linear);
        sampler
            .mipmap_mode
            .connect(graph.add_node(DtnConstant::new(MipmapMode::Off)));
        graph.add_node(sampler)
    };

    let mut pass = DtnFullscreenPass::new(
        include_str!("./lighting_fragment.wgsl"),
        wgpu::TextureFormat::Rgba8Unorm,
    )?;
    pass.label = Some("Lighting Pass".into());
    pass.render_size.connect(render_size);
    let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
    attachment.size.connect(render_size);
    attachment
        .clear_color
        .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 0.0))));
    pass.color_attachment.connect(graph.add_node(attachment));
    pass.input_pin("albedo_texture")?
        .connect(gbuffer_pass.output_pin_named("albedo")?)?;
    pass.input_pin("normal_texture")?
        .connect(gbuffer_pass.output_pin_named("normal")?)?;
    pass.input_pin("samp")?.connect(sampler)?;
    Ok(graph.add_node(pass))
}

// TODO apply the cleanups to all tests : same naming (vertex_shader, etc), same splitting. And maybe learn some guidelines from that ?
