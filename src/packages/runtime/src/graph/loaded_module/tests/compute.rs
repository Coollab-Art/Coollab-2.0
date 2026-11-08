//! Compute passes writing what they bind: two dispatches accumulating into one
//! storage buffer, then one drawing it into an image.

use super::*;
use crate::operations::{
    BindGroupLayoutDesc, BindingAccess, BindingDesc, BindingResourceDesc, OpBindGroupLayout,
    OpComputePass, OpComputePipeline, OpUninitializedImage, OpZeroedBuffer,
};

const VALUE_COUNT: i64 = 4;

/// The second dispatch adds to the first values the variable `count` says:
/// changed between two frames, the second frame shows what a simulation
/// starting with it shows - the second dispatch accumulates onto what the
/// first wrote this frame, never onto what it wrote itself last frame.
#[test]
fn changing_the_second_of_two_accumulating_dispatches_gives_what_a_cold_run_gives() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut blackboard = blackboard();
    register_count(&mut blackboard, 1);
    let mut simulation = runtime.instantiate(accumulating_module()).unwrap();
    let first = pixels_of_a_frame(&mut runtime, &mut simulation, &mut blackboard);
    set_count(&mut blackboard, 2);
    let second = pixels_of_a_frame(&mut runtime, &mut simulation, &mut blackboard);

    let mut cold_simulation = runtime.instantiate(accumulating_module()).unwrap();
    let cold = pixels_of_a_frame(&mut runtime, &mut cold_simulation, &mut blackboard);

    assert_eq!(second, cold);
    // Both dispatches added to value 0, only the first to value 3; the second
    // reached value 1 only once `count` was 2.
    assert!(first[0] > first[1]);
    assert_eq!(first[1], first[3]);
    assert_eq!(second[0], second[1]);
    assert!(second[1] > second[3]);
}

/// Ops: `ZeroedBuffer` (3), a pass adding 1 to every value (4), the same
/// pass adding 1 to the first `count` values (5), and a pass drawing value N
/// into the red of pixel (N, 0) (10).
fn accumulating_module() -> Arc<Module> {
    let mut sources = vec![Source::RenderSize];
    let render_size = OutputPinRef::Source(SourceIndex(0));
    let value_count = constant(&mut sources, Value::Int(IntValue(VALUE_COUNT)));
    let size_in_bytes = constant(&mut sources, Value::Int(IntValue(VALUE_COUNT * 4)));
    sources.push(Source::Variable(VariableId("count".to_owned())));
    let count = OutputPinRef::Source(SourceIndex(sources.len() - 1));
    let storage_buffer = |read_only| wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let operations = vec![
        compute_shader(ADD_ONE_WGSL), // 0
        layout(vec![storage_buffer(false)]), // 1
        pipeline(0, 1),               // 2
        Operation::ZeroedBuffer(OpZeroedBuffer {
            label: None,
            size_in_bytes: InputPin::new(size_in_bytes),
        }), // 3
        add_one(output_of(3), value_count), // 4
        add_one(output_of(4), count),       // 5
        compute_shader(DRAW_WGSL),          // 6
        layout(vec![
            storage_buffer(true),
            wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba8Unorm,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
        ]), // 7
        pipeline(6, 7), // 8
        Operation::UninitializedImage(OpUninitializedImage {
            label: None,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING,
            size: InputPin::new(render_size),
        }), // 9
        Operation::ComputePass(Box::new(OpComputePass {
            label: None,
            pipeline: InputPin::new(output_of(8)),
            bindings: vec![
                BindingDesc {
                    group_index: 0,
                    binding: 0,
                    resource: BindingResourceDesc::StorageBuffer {
                        buffer: InputPin::new(output_of(5)),
                        access: BindingAccess::Read,
                    },
                },
                BindingDesc {
                    group_index: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageTexture {
                        image: InputPin::new(output_of(9)),
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        access: BindingAccess::Write,
                    },
                },
            ],
            workgroup_count_x: InputPin::new(value_count),
            workgroup_count_y: None,
            workgroup_count_z: None,
        })), // 10
    ];
    module_of(Function {
        operations,
        sources,
        output: Some(output_of(10)),
        variables: vec![],
    })
}

const ADD_ONE_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> values: array<f32>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    values[id.x] += 1.0;
}
";

const DRAW_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> values: array<f32>;
@group(0) @binding(1) var image: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    textureStore(image, vec2u(id.x, 0u), vec4f(values[id.x] / 4.0, 0.0, 0.0, 1.0));
}
";

fn compute_shader(code: &str) -> Operation {
    Operation::ShaderModule(OpShaderModule {
        label: None,
        code: code.to_owned(),
        language: ShaderLanguage::Wgsl,
        stage: ShaderStage::Compute,
        entry_point: "main".to_owned(),
    })
}

/// A group-0 layout of `types`, at bindings 0, 1, ...
fn layout(types: Vec<wgpu::BindingType>) -> Operation {
    Operation::BindGroupLayout(OpBindGroupLayout {
        label: None,
        layout: BindGroupLayoutDesc {
            entries: types
                .into_iter()
                .enumerate()
                .map(|(binding, ty)| wgpu::BindGroupLayoutEntry {
                    binding: binding as u32,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty,
                    count: None,
                })
                .collect(),
        },
    })
}

fn pipeline(shader: usize, layout: usize) -> Operation {
    Operation::ComputePipeline(OpComputePipeline {
        label: None,
        compute_shader: InputPin::new(output_of(shader)),
        bind_group_layouts: vec![Some(InputPin::new(output_of(layout)))],
    })
}

/// `ADD_ONE_WGSL` (pipeline 2) over the first `count` of `values`.
fn add_one(values: OutputPinRef, count: OutputPinRef) -> Operation {
    Operation::ComputePass(Box::new(OpComputePass {
        label: None,
        pipeline: InputPin::new(output_of(2)),
        bindings: vec![BindingDesc {
            group_index: 0,
            binding: 0,
            resource: BindingResourceDesc::StorageBuffer {
                buffer: InputPin::new(values),
                access: BindingAccess::Write,
            },
        }],
        workgroup_count_x: InputPin::new(count),
        workgroup_count_y: None,
        workgroup_count_z: None,
    }))
}

fn register_count(blackboard: &mut Blackboard, count: i64) {
    blackboard.register(
        VariableId("count".to_owned()),
        NamedVariable {
            name: "count".to_owned(),
            value: ValueWithMetadata::Int(IntValue(count), IntMetadata::default()),
        },
    );
}

fn set_count(blackboard: &mut Blackboard, count: i64) {
    let ValueWithMetadata::Int(value, _) = &mut blackboard
        .get_mut(VariableIdRef::new("count"))
        .unwrap()
        .value
    else {
        panic!("the count is an int");
    };
    *value = IntValue(count);
}

/// The red of the first row's pixels after one frame: value N, a quarter per
/// unit, at pixel N.
fn pixels_of_a_frame(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    blackboard: &mut Blackboard,
) -> Vec<u8> {
    runtime
        .step_by(simulation, blackboard, Duration::from_millis(16), Some(size()))
        .unwrap();
    let output = runtime.render(simulation, blackboard, size()).unwrap().unwrap();
    let pixels = runtime
        .with_frame(|ctx| output.to_cpu_image_rgba8(ctx))
        .unwrap();
    (0..VALUE_COUNT as u32)
        .map(|x| pixels.get_pixel(x, 0).0[0])
        .collect()
}
