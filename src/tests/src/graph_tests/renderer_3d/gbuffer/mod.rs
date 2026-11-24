//! Deferred shading in two passes: a mesh pass writes a cube's albedo, normal and
//! depth into three attachments, and a fullscreen pass reads all three back
//! through samplers to light it. The picture is all four side by side - the lit
//! result, then the three G-buffer targets that produced it - so a pass writing
//! the wrong target, or a sampler bound to the wrong one, shows up as the
//! *contents* of a panel rather than as a uniformly broken image.
//!
//! The normal target holds directions mapped into 8 bits, which the lighting
//! pass reads as floats: the compiler unmaps them, not the shader. Being no
//! colour, the normals are seen through a view mapping them into [0, 1].

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{
    DtnConstantSampler, DtnDepthToImage, DtnFullscreenPass, DtnInitialColorAttachment,
    DtnInitialDepthStencilAttachment, DtnMeshPass, NO_ANISOTROPY,
};
use compiler::image::DtnSquareRenderSize;
use compiler::ir::*;
use compiler::pin::*;
use isf::DtnSideBySide;
use runtime::operations::prelude::{
    DtyColorImage, DtyImageSize, IndexData, MipmapMode, SamplerAddressModes, SamplerFilter,
};
use runtime::operations::wgpu;
use slots::prelude::*;
use slots::{Accepts, CoordinateSpace, DirectionStorage, Encoding, FloatWidth, NormalizedWidth};

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.add_node(DtnSquareRenderSize::new());
    let gbuffer_pass = gbuffer_pass(&mut graph, render_size)?;
    let lighting_pass = lighting_pass(&mut graph, render_size, &gbuffer_pass)?;

    let depth_image = {
        let mut depth_image = DtnDepthToImage::new();
        depth_image
            .depth
            .connect(gbuffer_pass.output_pin_named("depth")?)?;
        graph.add_node(depth_image)
    };

    let normal_view = normal_view(&mut graph, render_size, &gbuffer_pass)?;

    let side_by_side = {
        let mut side_by_side = DtnSideBySide::new();
        side_by_side.add_image(lighting_pass);
        side_by_side.add_image(gbuffer_pass.output_pin_named("albedo")?)?;
        side_by_side.add_image(normal_view);
        side_by_side.add_image(depth_image);
        graph.add_node(side_by_side)
    };
    graph.set_output(side_by_side);
    Ok(Box::new(graph))
}

fn gbuffer_pass(graph: &mut DataGraph, render_size: OutputPin<DtyImageSize>) -> Result<OutputPins> {
    let (vertices, indices) = cube_mesh();

    let depth_stencil_attachment = {
        let mut attachment = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
        attachment.size.connect(render_size);
        graph.add_node(attachment)
    };

    let make_transparent_color_attachment = |graph: &mut DataGraph, encoding| {
        let mut attachment = DtnInitialColorAttachment::new(encoding).unwrap();
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(attachment)
    };
    let albedo_color_attachment =
        make_transparent_color_attachment(graph, Encoding::SRGB_U8_STRAIGHT);
    let normal_color_attachment = make_transparent_color_attachment(graph, MAPPED_NORMALS);

    let mut pass = DtnMeshPass::new(
        include_str!("./gbuffer_vertex.wgsl"),
        include_str!("./gbuffer_fragment.wgsl"),
        TextureReads::NONE,
    )?;
    pass.label = Some("G-Buffer Pass".into());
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
    pass.add_baked_vertex_buffer(
        graph,
        &["position", "normal"],
        wgpu::VertexStepMode::Vertex,
        vertices,
    )?;
    pass.set_baked_indices(graph, IndexData::U32(indices));

    Ok(graph.add_node(pass))
}

fn lighting_pass(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    gbuffer_pass: &OutputPins,
) -> Result<OutputPin<DtyColorImage>> {
    // The final pass resolves the G-buffer 1:1, so it never minifies and has no use for the mip chain.
    let sampler = graph.add_node(DtnConstantSampler::new(
        SamplerFilter::Linear,
        MipmapMode::Off,
        NO_ANISOTROPY,
        SamplerAddressModes::default(),
    ));

    let mut pass = DtnFullscreenPass::new(
        include_str!("./lighting_fragment.wgsl"),
        wgpu::TextureFormat::Rgba8Unorm,
        TextureReads::ByName(vec![
            (
                "t_albedo".to_owned(),
                Accepts::only(Encoding::SRGB_U8_STRAIGHT),
            ),
            ("t_normal".to_owned(), Accepts::only(FLOAT_NORMALS)),
        ]),
    )?;
    pass.label = Some("Lighting Pass".into());
    let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
    attachment.size.connect(render_size);
    attachment
        .clear_color
        .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
    pass.color_attachment.connect(graph.add_node(attachment));
    pass.input_pin("t_albedo")?
        .connect(gbuffer_pass.output_pin_named("albedo")?)?;
    pass.input_pin("t_normal")?
        .connect(gbuffer_pass.output_pin_named("normal")?)?;
    pass.input_pin("s_gbuffer")?.connect(sampler)?;
    graph.add_node(pass).try_typed()
}

/// The normal target as a colour where the albedo says a surface was drawn,
/// transparent elsewhere.
fn normal_view(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    gbuffer_pass: &OutputPins,
) -> Result<OutputPin<DtyColorImage>> {
    let mut pass = DtnFullscreenPass::new(
        include_str!("./normal_view_fragment.wgsl"),
        wgpu::TextureFormat::Rgba8Unorm,
        TextureReads::ByName(vec![
            (
                "t_albedo".to_owned(),
                Accepts::only(Encoding::SRGB_U8_STRAIGHT),
            ),
            ("t_normal".to_owned(), Accepts::only(FLOAT_NORMALS)),
        ]),
    )?;
    pass.label = Some("Normal View".into());
    let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
    attachment.size.connect(render_size);
    attachment
        .clear_color
        .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
    pass.color_attachment.connect(graph.add_node(attachment));
    pass.input_pin("t_albedo")?
        .connect(gbuffer_pass.output_pin_named("albedo")?)?;
    pass.input_pin("t_normal")?
        .connect(gbuffer_pass.output_pin_named("normal")?)?;
    graph.add_node(pass).try_typed()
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

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// What the G-buffer pass writes its normals as: mapped into 8 bits.
const MAPPED_NORMALS: Encoding = Encoding::Direction3D {
    storage: DirectionStorage::Mapped(NormalizedWidth::U8),
    space: CoordinateSpace::World,
};
/// What the passes reading them accept: directions as they are.
const FLOAT_NORMALS: Encoding = Encoding::Direction3D {
    storage: DirectionStorage::Float(FloatWidth::F16),
    space: CoordinateSpace::World,
};
