//! The two `DepthStencilState` knobs that decide whether geometry occludes,
//! shown as three panels over identical geometry: two overlapping triangles, the
//! near magenta one drawn *first* and the far cyan one *second*.
//!
//! 1. `Less` + writes on - the real depth test. Cyan is drawn second and still
//!    loses the overlap, so magenta stays in front.
//! 2. `Always` + writes on - nothing is compared, so cyan paints over magenta.
//! 3. `Less` + writes off - nothing records depth, so the comparison always sees
//!    the cleared far plane and cyan passes it.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{
    DtnInitialColorAttachment, DtnInitialDepthStencilAttachment, DtnMeshPass,
};
use compiler::image::DtnSquareRenderSize;
use compiler::ir::*;
use compiler::pin::*;
use isf::DtnSideBySide;
use runtime::operations::{prelude::DtyImageSize, wgpu};
use slots::Encoding;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.add_node(DtnSquareRenderSize::new());

    let depth_test_on = triangles_pass(
        &mut graph,
        render_size,
        wgpu::CompareFunction::Less,
        DepthWrite::On,
    )?;
    let no_comparison = triangles_pass(
        &mut graph,
        render_size,
        wgpu::CompareFunction::Always,
        DepthWrite::On,
    )?;
    let no_writes = triangles_pass(
        &mut graph,
        render_size,
        wgpu::CompareFunction::Less,
        DepthWrite::Off,
    )?;

    let side_by_side = {
        let mut side_by_side = DtnSideBySide::new();
        side_by_side.add_image(depth_test_on.output_pin_named("color")?)?;
        side_by_side.add_image(no_comparison.output_pin_named("color")?)?;
        side_by_side.add_image(no_writes.output_pin_named("color")?)?;
        graph.add_node(side_by_side)
    };

    graph.set_output(side_by_side);
    Ok(Box::new(graph))
}

/// Enum so the call sites read without a bare bool.
#[derive(Clone, Copy)]
enum DepthWrite {
    On,
    Off,
}

fn triangles_pass(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    depth_compare: wgpu::CompareFunction,
    depth_write: DepthWrite,
) -> Result<OutputPins> {
    let depth_stencil_attachment = {
        let mut attachment = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
        attachment.size.connect(render_size);
        graph.add_node(attachment)
    };

    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(attachment)
    };

    let mut pass = DtnMeshPass::new(VERTEX_WGSL, FRAGMENT_WGSL, TextureReads::NONE)?;
    pass.label = Some(format!(
        "Depth compare {depth_compare:?}, writes {}",
        match depth_write {
            DepthWrite::On => "on",
            DepthWrite::Off => "off",
        }
    ));
    pass.depth_stencil_state = Some(wgpu::DepthStencilState {
        depth_compare: Some(depth_compare),
        depth_write_enabled: Some(matches!(depth_write, DepthWrite::On)),
        ..default_depth_stencil_state(DEPTH_FORMAT)
    });
    pass.set_depth_stencil_attachment(depth_stencil_attachment);
    pass.add_color_target(
        "color",
        wgpu::TextureFormat::Rgba8Unorm.into(),
        color_attachment,
    )?;
    pass.add_baked_vertex_buffer(
        graph,
        &["position", "color"],
        wgpu::VertexStepMode::Vertex,
        two_overlapping_triangles(),
    )?;

    Ok(graph.add_node(pass))
}

/// Two triangles as `[X, Y, Z,  R, G, B]` per vertex, offset diagonally so they
/// overlap in the middle. Positions are already in clip space, so a bigger `Z` is
/// farther away under a `Less` comparison. The far one is second on purpose - see
/// the module doc.
fn two_overlapping_triangles() -> Vec<f32> {
    #[rustfmt::skip]
    let vertices = vec![
        // Near, magenta (z = 0.3)
        -0.2,  0.3, 0.3,  1.0, 0.0, 1.0,
        -0.7, -0.6, 0.3,  1.0, 0.0, 1.0,
         0.3, -0.6, 0.3,  1.0, 0.0, 1.0,
        // Far, cyan (z = 0.6)
         0.2,  0.7, 0.6,  0.0, 1.0, 1.0,
        -0.3, -0.2, 0.6,  0.0, 1.0, 1.0,
         0.7, -0.2, 0.6,  0.0, 1.0, 1.0,
    ];
    vertices
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

const VERTEX_WGSL: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) color: vec3f,
};
@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) color: vec3f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 1.0);
    out.color = color;
    return out;
}
";

const FRAGMENT_WGSL: &str = r"
@fragment
fn main(@location(0) color: vec3f) -> @location(0) vec4f {
    return vec4f(color, 1.0);
}
";
