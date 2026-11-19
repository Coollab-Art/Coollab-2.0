//! Covers what `DtnMeshPass` cannot get from reflection: a per-instance step
//! mode, and the `instance_start`/`instance_end` pins driven by variables. One
//! triangle in slot 0 and three per-instance offsets in slot 1 give three
//! magenta triangles; the config's sub-range overrides hide some of them.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass};
use compiler::ir::*;
use runtime::operations::{prelude::DtyInteger, wgpu};
use slots::Encoding;
use slots::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let vertices = vec![
        0.0f32, 0.2, // top
        -0.2, -0.2, // bottom left
        0.2, -0.2, // bottom right
    ];

    let instances = vec![
        -0.5f32, 0.0, // instance 0: left
        0.0, 0.0, // instance 1: center
        0.5, 0.0, // instance 2: right
    ];

    let render_size = graph.render_size();

    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT);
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
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["offset"],
            wgpu::VertexStepMode::Instance,
            instances,
        )?;
        // `vertex_end` is left absent: the three vertices the buffer holds are
        // exactly what we want drawn.
        pass.set_instance_start(graph.add_node(uint_variable("instance_start", 0)));
        pass.set_instance_end(graph.add_node(uint_variable("instance_end", 3)));
        graph.add_node(pass)
    };

    graph.set_output(mesh_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}

/// The json5 config overrides these per variant to render a sub-range.
fn uint_variable(name: &str, default: u32) -> DtnVariable<DtyInteger> {
    DtnVariable::<DtyInteger>::new(
        VariableId(name.to_owned()),
        NamedVariable {
            name: name.to_owned(),
            value: ValueWithMetadata::Integer(
                IntegerValue(default.into()),
                IntegerMetadata::default(),
            ),
        },
    )
}

const VERTEX_WGSL: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
};

@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) offset: vec2f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position + offset, 0.0, 1.0);
    return out;
}
";

const FRAGMENT_WGSL: &str = r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 1.0, 1.0);
}
";
