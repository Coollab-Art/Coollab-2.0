//! A pass with a depth attachment and **no color attachments** - the shape a
//! shadow map or a depth prepass takes, and the only test that builds a pipeline
//! whose fragment stage returns nothing. `DtnDepthToImage` turns the resulting
//! depth texture into grayscale so the snapshot has something to compare: the
//! cleared far plane is white, and the two triangles read as distinct grays
//! because each wrote its own depth.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{DtnDepthToImage, DtnInitialDepthStencilAttachment, DtnMeshPass};
use compiler::ir::*;
use runtime::operations::wgpu;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.render_size();

    let depth_stencil_attachment = {
        let mut attachment = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
        attachment.size.connect(render_size);
        graph.add_node(attachment)
    };

    let depth_pass = {
        let mut pass = DtnMeshPass::new(VERTEX_WGSL, FRAGMENT_WGSL, TextureReads::NONE)?;
        pass.label = Some("Depth-Only Pass".into());
        pass.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
        pass.set_depth_stencil_attachment(depth_stencil_attachment);
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["position"],
            wgpu::VertexStepMode::Vertex,
            two_triangles_at_different_depths(),
        )?;
        graph.add_node(pass)
    };

    let depth_image = {
        let mut depth_image = DtnDepthToImage::new();
        depth_image
            .depth
            .connect(depth_pass.output_pin_named("depth")?)?;
        graph.add_node(depth_image)
    };

    graph.set_output(depth_image);
    Ok(Box::new(graph))
}

/// Positions only, as `[X, Y, Z]` per vertex and already in clip space, so `Z` is
/// the written depth directly. Two overlapping triangles at different depths, so
/// the visualized result has three distinct levels rather than one flat one.
fn two_triangles_at_different_depths() -> Vec<f32> {
    #[rustfmt::skip]
    let vertices = vec![
        // Near (z = 0.3)
        -0.2,  0.3, 0.3,
        -0.7, -0.6, 0.3,
         0.3, -0.6, 0.3,
        // Far (z = 0.6)
         0.2,  0.7, 0.6,
        -0.3, -0.2, 0.6,
         0.7, -0.2, 0.6,
    ];
    vertices
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

const VERTEX_WGSL: &str = r"
@vertex
fn main(@location(0) position: vec3f) -> @builtin(position) vec4f {
    return vec4f(position, 1.0);
}
";

/// The pipeline still requires a fragment stage, so this is an empty entry point
/// with no outputs - matching the pass's empty color targets.
const FRAGMENT_WGSL: &str = r"
@fragment
fn main() {}
";
