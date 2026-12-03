//! Device objects - shaders, pipelines, layouts, samplers - kept in the store
//! as soon as they are made, and looked up whenever needed: a shader shared
//! by two pipelines compiles once, and a pipeline made in a step outlives its
//! simulation.

use super::runtime_encodings::rendering_into_a_join;
use super::*;
use crate::Counter;
use crate::operations::{ColorTargetDesc, OpRenderPipeline, TargetFormat};

const VERTEX_SHADER: &str = r"
@vertex
fn main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index % 2u) * 2.0 - 1.0, f32(index / 2u) * 2.0 - 1.0, 0.0, 1.0);
}";

/// A pipeline of `VERTEX_SHADER` and a fragment shader returning `color`,
/// the function's output.
fn pipeline_returning(color: &str) -> DataFunctionCode {
    let shader = |code: String, stage| {
        Operation::ShaderModule(OpShaderModule {
            code,
            language: ShaderLanguage::Wgsl,
            stage,
            entry_point: "main".to_owned(),
        })
    };
    DataFunctionCode {
        operations: vec![
            shader(VERTEX_SHADER.to_owned(), ShaderStage::Vertex),
            shader(
                format!("@fragment fn main() -> @location(0) vec4f {{ return {color}; }}"),
                ShaderStage::Fragment,
            ),
            Operation::RenderPipeline(OpRenderPipeline {
                vertex_shader: InputPin::new(output_of(0)),
                fragment_shader: InputPin::new(output_of(1)),
                primitive: wgpu::PrimitiveState::default(),
                color_targets: vec![ColorTargetDesc {
                    format: TargetFormat::Fixed(wgpu::TextureFormat::Rgba8Unorm),
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                }],
                depth_stencil: None,
                bind_group_layouts: vec![],
                vertex_buffer_layouts: vec![],
            }),
        ],
        output_types: vec![
            vec![DataType::SHADER],
            vec![DataType::SHADER],
            vec![DataType::RENDER_PIPELINE],
        ],
        outputs: vec![DataFunctionOutput::untyped(output_of(2))],
        ..DataFunctionCode::default()
    }
}

/// The vertex shader is published though nothing re-reads it: the second
/// graph's pipeline, of another fragment shader, finds it in the store.
#[test]
fn a_shader_shared_by_two_pipelines_compiles_once() {
    let mut runtime = Runtime::new_headless().unwrap();
    let (counts, _) = counted(&mut runtime, |runtime| {
        let white = runtime.instantiate(executable_of(pipeline_returning("vec4f(1.0)")));
        let black = runtime.instantiate(executable_of(pipeline_returning("vec4f(0.0)")));
        (white.unwrap(), black.unwrap())
    });
    assert_eq!(
        counts.by_op_kind(Counter::OpsExecuted),
        [
            (OperationKind::ShaderModule, 3),
            (OperationKind::RenderPipeline, 2)
        ]
    );
}

/// The pipeline's target is known only in a step, where an output is
/// otherwise published only once its key is asked for again: the next
/// simulation of the same graph finds it.
#[test]
fn a_pipeline_made_in_a_step_is_found_by_the_next_simulation_of_its_graph() {
    let mut runtime = Runtime::new_headless().unwrap();
    let executable = executable_of(rendering_into_a_join());
    let step_a_new_simulation = |runtime: &mut Runtime| {
        let mut simulation = runtime.instantiate(executable.clone()).unwrap();
        step(runtime, &mut simulation);
    };
    let (first, _) = counted(&mut runtime, step_a_new_simulation);
    assert_eq!(first.get(Counter::PipelinesLinked), 1);
    let (second, _) = counted(&mut runtime, step_a_new_simulation);
    assert_eq!(second.get(Counter::PipelinesLinked), 0);
}
