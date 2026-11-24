//! The baseline `DtnMeshPass`: one interleaved position+normal vertex buffer, an
//! index buffer, and a single color target - no depth, no second pass. A shaded
//! cube on a transparent background; the simplest thing that proves the mesh
//! path works, so a failure here means a failure everywhere downstream.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass};
use compiler::ir::*;
use runtime::operations::prelude::IndexData;
use runtime::operations::wgpu;
use slots::Encoding;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.render_size();

    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(attachment)
    };

    let mesh_pass = {
        let (vertices, indices) = cube_mesh();
        let mut pass = DtnMeshPass::new(
            include_str!("./vertex.wgsl"),
            include_str!("./fragment.wgsl"),
            TextureReads::NONE,
        )?;
        pass.add_color_target(
            "color",
            wgpu::TextureFormat::Rgba8Unorm.into(),
            color_attachment,
        )?;
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["position", "normal"],
            wgpu::VertexStepMode::Vertex,
            vertices,
        )?;
        pass.set_baked_indices(&mut graph, IndexData::U32(indices));
        graph.add_node(pass)
    };

    graph.set_output(mesh_pass.output_pin_named("color")?);
    Ok(Box::new(graph))
}

/// Position and normal interleaved, as `[X, Y, Z,  Nx, Ny, Nz]` per vertex. Each
/// face gets its own four vertices so its normal points straight out of it.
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

    // Back-to-front (painter's order): this pass has no depth buffer, so the last
    // face drawn wins every pixel. The three faces the projection hides go first,
    // then the three it shows - otherwise the bottom face, drawn last in geometric
    // order, paints over the front of the cube.
    let indices = vec![
        // Facing away
        0, 1, 2, 2, 3, 0, // Front face (+Z)
        8, 9, 10, 10, 11, 8, // Right face (+X)
        20, 21, 22, 22, 23, 20, // Bottom face (-Y)
        // Facing the viewer
        4, 5, 6, 6, 7, 4, // Back face (-Z)
        12, 13, 14, 14, 15, 12, // Left face (-X)
        16, 17, 18, 18, 19, 16, // Top face (+Y)
    ];

    (vertices, indices)
}
