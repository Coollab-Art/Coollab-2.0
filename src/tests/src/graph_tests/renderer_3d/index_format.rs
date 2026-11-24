//! An index buffer's width reaches the draw rather than being assumed. Three
//! sources, one reference: the same quad indexed as 16-bit, as 32-bit, and
//! through the `narrowest` chooser must all render identically, which only holds
//! if `IndexBufferData::format` is what `set_index_buffer` binds with.
//!
//! The picture proves it because a misread width is catastrophic rather than
//! subtle - reading `[0, 1, 2, 2, 1, 3]` stored as `u16` through a `u32` view
//! pairs the values up (`0x0001_0000` and friends), so the quad vanishes instead
//! of shifting slightly. Nothing here but flat-coloured geometry: no texture, no
//! depth, no blending, so a difference can only come from the indices.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass};
use compiler::ir::*;
use runtime::operations::prelude::IndexData;
use runtime::operations::wgpu;
use slots::Encoding;
use slots::prelude::*;

/// The six indices fit in either width, so the two sources differ in nothing but
/// the format the buffer declares.
const INDICES: [u32; 6] = [0, 1, 2, 2, 1, 3];

pub fn test_u16() -> Result<Box<dyn ErasedDataNode>> {
    indexed_quad(IndexData::U16(
        INDICES.iter().map(|index| *index as u16).collect(),
    ))
}

pub fn test_u32() -> Result<Box<dyn ErasedDataNode>> {
    indexed_quad(IndexData::U32(INDICES.to_vec()))
}

/// The production chooser - what model import calls - landing on the same
/// picture. Not just `test_u16` again: these indices repeat values (`2` and `1`
/// twice), so a `narrowest` that mangled or deduplicated elements while still
/// picking the right *width* would draw a broken quad here and still satisfy the
/// unit test on `IndexData`.
pub fn test_narrowest() -> Result<Box<dyn ErasedDataNode>> {
    indexed_quad(IndexData::narrowest(INDICES.to_vec()))
}

fn indexed_quad(indices: IndexData) -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Four corners, drawn as two triangles by the six indices.
    let vertices = vec![
        -0.6f32, -0.6, // bottom left
        0.6, -0.6, // bottom right
        -0.6, 0.6, // top left
        0.6, 0.6, // top right
    ];

    let render_size = graph.render_size();

    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(attachment)
    };

    let mesh_pass = {
        let mut pass = DtnMeshPass::new(VERTEX_WGSL, FRAGMENT_WGSL, TextureReads::NONE)?;
        pass.add_color_target(
            "color",
            wgpu::TextureFormat::Rgba8Unorm.into(),
            color_attachment,
        )?;
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["position"],
            wgpu::VertexStepMode::Vertex,
            vertices,
        )?;
        pass.set_baked_indices(&mut graph, indices);
        graph.add_node(pass)
    };

    graph.set_output(mesh_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}

const VERTEX_WGSL: &str = r"
@vertex
fn main(@location(0) position: vec2f) -> @builtin(position) vec4f {
    return vec4f(position, 0.0, 1.0);
}
";

const FRAGMENT_WGSL: &str = r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(0.9, 0.5, 0.2, 1.0);
}
";
