//! Compute passes writing what they bind: two dispatches accumulating into one
//! storage buffer, then one drawing it into an image; a buffer state
//! accumulating across steps; a target held elsewhere written fresh or into a
//! copy.

use super::*;
use crate::operations::{
    BindGroupLayoutDesc, Binding, BindingAccess, BindingLocation, BindingResource,
    OpBindGroupLayout, OpComputePass, OpComputePipeline, OpUninitializedImage, OpZeroedBuffer,
    uninitialized_image_spec,
};
use crate::{OpOutcome, OpProfiler, OperationKind};
use std::num::NonZeroUsize;

const VALUE_COUNT: i64 = 4;

/// The second dispatch adds to the first values the variable `count` says:
/// changed between two frames, the second frame shows what a simulation
/// starting with it shows - the second dispatch accumulates onto what the
/// first wrote this frame, never onto what it wrote itself last frame.
#[test]
fn changing_the_second_of_two_accumulating_dispatches_gives_what_a_cold_run_gives() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut blackboard = Blackboard::default();
    set_int(&mut blackboard, "count", 1);
    let mut simulation = runtime.instantiate(accumulating_module()).unwrap();
    let first = pixels_of_a_frame(&mut runtime, &mut simulation, &mut blackboard);
    set_int(&mut blackboard, "count", 2);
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
    let mut pool = Pool::default();
    let render_size = Operand::Parameter(0);
    let value_count = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
    let count = variable(&mut pool, "count");
    let mut operations = vec![
        compute_shader(ADD_ONE_WGSL),        // 0
        layout(vec![storage_buffer(false)]), // 1
        pipeline(0, 1),                      // 2
        Operation::ZeroedBuffer(OpZeroedBuffer {
            label: None,
            element: Encoding::Number(FloatWidth::F32),
            length: InputPin::new(value_count),
        }), // 3
        add_one(output_of(3), value_count),  // 4
        add_one(output_of(4), count),        // 5
    ];
    operations.extend(draw(6, output_of(5), render_size, value_count)); // 6 to 10
    module_of(Function {
        operations,
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![FunctionOutput::untyped(output_of(10))],
        variables: vec![],
        states: BTreeMap::new(),
    })
}

fn storage_buffer(read_only: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

/// Ops drawing `values` with `DRAW_WGSL`, the first of them at index
/// `first`: the shader, its layout, its pipeline, the image of
/// `render_size`, and the pass drawing (`first + 4`, the image).
fn draw(
    first: usize,
    values: Operand,
    render_size: Operand,
    value_count: Operand,
) -> Vec<Operation> {
    vec![
        compute_shader(DRAW_WGSL), // first
        layout(vec![
            storage_buffer(true),
            wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba8Unorm,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
        ]), // first + 1
        pipeline(first, first + 1), // first + 2
        Operation::UninitializedImage(OpUninitializedImage {
            label: None,
            encoding: Encoding::SRGB_U8_STRAIGHT,
            extra_usage: wgpu::TextureUsages::STORAGE_BINDING,
            size: InputPin::new(render_size),
        }), // first + 3
        Operation::ComputePass(Box::new(OpComputePass {
            label: None,
            pipeline: InputPin::new(output_of(first + 2)),
            bindings: vec![
                Binding {
                    location: location(0),
                    resource: BindingResource::StorageBuffer {
                        buffer: InputPin::new(values),
                        element: Encoding::Number(FloatWidth::F32),
                        access: BindingAccess::Read,
                    },
                },
                Binding {
                    location: location(1),
                    resource: BindingResource::StorageTexture {
                        image: InputPin::new(output_of(first + 3)),
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        access: BindingAccess::Write(WriteMode::Update),
                    },
                },
            ],
            workgroup_count_x: InputPin::new(value_count),
            workgroup_count_y: None,
            workgroup_count_z: None,
        })), // 10
    ]
}

/// Each step adds one to every value the buffer state held the step before:
/// after N steps, every value is N, which each frame draws.
#[test]
fn a_buffer_state_accumulates_across_steps() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut blackboard = Blackboard::default();
    let mut simulation = runtime.instantiate(buffer_state_module()).unwrap();
    let reds: Vec<u8> = (0..3)
        .map(|_| pixels_of_a_frame(&mut runtime, &mut simulation, &mut blackboard)[0])
        .collect();
    // A quarter per unit: 1, 2 and 3 quarters of full red.
    assert!(reds[0].abs_diff(64) <= 1, "{reds:?}");
    assert!(reds[1].abs_diff(128) <= 1, "{reds:?}");
    assert!(reds[2].abs_diff(191) <= 1, "{reds:?}");
}

/// A dispatch's GPU time goes to the op that ran it, back a frame or two
/// later.
#[test]
fn a_profiled_dispatch_gets_its_gpu_time() {
    let mut runtime = Runtime::new_headless().unwrap();
    if !runtime
        .gpu()
        .device
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY)
    {
        return; // Profiles have CPU times only on such a device.
    }
    let mut blackboard = Blackboard::default();
    let mut simulation = runtime.instantiate(buffer_state_module()).unwrap();
    let mut profiler = OpProfiler::new();
    profiled_step(
        &mut runtime,
        &mut simulation,
        &mut blackboard,
        &mut profiler,
    );
    runtime.wait_until_idle().unwrap();
    runtime.poll_profiles(&mut profiler).unwrap();
    let profile = profiler.latest(PullKind::Step).unwrap();
    let dispatch = profile
        .samples
        .iter()
        .find(|sample| {
            sample.kind == OperationKind::ComputePass && sample.outcome == OpOutcome::Executed
        })
        .unwrap_or_else(|| panic!("no dispatch ran: {profile:?}"));
    assert!(dispatch.gpu_time.is_some(), "{dispatch:?}");
    assert!(profile.gpu_time.timed().is_some());
}

/// An export rendering a buffer state's simulation at another size between
/// two steps runs the update again, into a copy of what the state holds: the
/// next step adds to what the last step wrote, exactly as without it.
#[test]
fn an_export_between_two_steps_does_not_disturb_a_buffer_state() {
    let mut runtime = Runtime::new_headless().unwrap();
    let shown = |runtime: &mut Runtime, export_size: Option<ImageSize>| {
        let mut blackboard = Blackboard::default();
        let mut simulation = runtime.instantiate(buffer_state_module()).unwrap();
        (0..3)
            .map(|_| {
                pixels_of_a_frame_exported_at(
                    runtime,
                    &mut simulation,
                    &mut blackboard,
                    export_size,
                )
            })
            .collect::<Vec<_>>()
    };
    let without_export = shown(&mut runtime, None);
    let with_export = shown(&mut runtime, Some(ImageSize::new(8, 8).unwrap()));
    assert_eq!(with_export, without_export);
}

/// Ops: `ADD_ONE_WGSL`'s pipeline (0 to 2), the state's value a step ago (3),
/// one added to each value (4), written as its next value (5), and drawn as
/// in `accumulating_module` (6 to 10). The state starts zeroed.
fn buffer_state_module() -> Arc<Module> {
    const STATE: StateId = StateId(0);
    let mut functions = ModuleBuilder::new();
    let zeroed = {
        let mut pool = Pool::default();
        let length = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
        functions
            .add(Function {
                operations: vec![Operation::ZeroedBuffer(OpZeroedBuffer {
                    label: None,
                    element: Encoding::Number(FloatWidth::F32),
                    length: InputPin::new(length),
                })],
                constants: pool.constants,
                variables_read: pool.variables_read,
                parameters: BTreeMap::new(),
                outputs: vec![FunctionOutput::untyped(output_of(0))],
                ..Function::default()
            })
            .unwrap()
    };
    let mut pool = Pool::default();
    let render_size = Operand::Parameter(0);
    let value_count = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
    let steps_ago = constant(&mut pool, Value::Integer(IntegerValue(1)));
    let mut operations = vec![
        compute_shader(ADD_ONE_WGSL),        // 0
        layout(vec![storage_buffer(false)]), // 1
        pipeline(0, 1),                      // 2
        Operation::StateRead(OpStateRead {
            label: None,
            id: STATE,
            steps_ago: InputPin::new(steps_ago),
            roles: ForwardedRoles::default(),
        }), // 3
        add_one(output_of(3), value_count),  // 4
        Operation::StateWrite(OpStateWrite {
            label: None,
            id: STATE,
            next: UntypedInputPin { from: output_of(4) },
        }), // 5
    ];
    operations.extend(draw(6, output_of(4), render_size, value_count)); // 6 to 10
    let entry = Function {
        operations,
        constants: pool.constants,
        variables_read: pool.variables_read,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![FunctionOutput::untyped(output_of(10))],
        variables: vec![],
        states: BTreeMap::from([(
            STATE,
            StateDeclaration {
                data_type: DataType::NUMBER_BUFFER,
                history_depth: NonZeroUsize::MIN,
                initial: zeroed,
            },
        )]),
    };
    Arc::new(functions.finish(entry).unwrap())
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

/// Group 0's binding `binding_index`.
fn location(binding_index: u32) -> BindingLocation {
    BindingLocation {
        group_index: 0,
        binding_index,
    }
}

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
fn add_one(values: Operand, count: Operand) -> Operation {
    Operation::ComputePass(Box::new(OpComputePass {
        label: None,
        pipeline: InputPin::new(output_of(2)),
        bindings: vec![Binding {
            location: location(0),
            resource: BindingResource::StorageBuffer {
                buffer: InputPin::new(values),
                element: Encoding::Number(FloatWidth::F32),
                access: BindingAccess::Write(WriteMode::Update),
            },
        }],
        workgroup_count_x: InputPin::new(count),
        workgroup_count_y: None,
        workgroup_count_z: None,
    }))
}

/// The red of the first row's pixels after one frame: value N, a quarter per
/// unit, at pixel N.
fn pixels_of_a_frame(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    blackboard: &mut Blackboard,
) -> Vec<u8> {
    pixels_of_a_frame_exported_at(runtime, simulation, blackboard, None)
}

/// `pixels_of_a_frame`, with an export at `export_size`, if any, rendered
/// between the frame's step and its render.
fn pixels_of_a_frame_exported_at(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    blackboard: &mut Blackboard,
    export_size: Option<ImageSize>,
) -> Vec<u8> {
    step(runtime, simulation, blackboard);
    if let Some(export_size) = export_size {
        render_at(runtime, simulation, blackboard, export_size);
    }
    let output = render_at(runtime, simulation, blackboard, size());
    let pixels = runtime.to_cpu_image_rgba8(&output).unwrap();
    (0..VALUE_COUNT as u32)
        .map(|x| pixels.get_pixel(x, 0).0[0])
        .collect()
}

/// A target something else also holds - here a state, as the store does with
/// a published one - is written into a fresh texture when the pass says its
/// content is dead, and into a copy otherwise: the seeded texture is painted
/// green, and the row the shader leaves alone shows which it got.
#[test]
fn a_shared_target_overwritten_is_never_copied() {
    let green = [0, 255, 0, 255];
    assert_ne!(
        unwritten_pixel_of_a_shared_target(WriteMode::Overwrite),
        green
    );
    assert_eq!(unwritten_pixel_of_a_shared_target(WriteMode::Update), green);
}

/// The pixel the compute pass leaves alone in its target, written with
/// `mode` while a state holds the target too.
fn unwritten_pixel_of_a_shared_target(mode: WriteMode) -> [u8; 4] {
    let mut pool = Pool::default();
    let render_size = Operand::Parameter(0);
    let one = constant(&mut pool, Value::Integer(IntegerValue(1)));
    let operations = vec![
        compute_shader(FIRST_PIXEL_WGSL), // 0
        layout(vec![wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba8Unorm,
            view_dimension: wgpu::TextureViewDimension::D2,
        }]), // 1
        pipeline(0, 1),                   // 2
        Operation::UninitializedImage(OpUninitializedImage {
            label: None,
            encoding: Encoding::SRGB_U8_STRAIGHT,
            extra_usage: wgpu::TextureUsages::STORAGE_BINDING,
            size: InputPin::new(render_size),
        }), // 3
        Operation::StateWrite(OpStateWrite {
            label: None,
            id: StateId(7),
            next: UntypedInputPin { from: output_of(3) },
        }), // 4
        Operation::ComputePass(Box::new(OpComputePass {
            label: None,
            pipeline: InputPin::new(output_of(2)),
            bindings: vec![Binding {
                location: location(0),
                resource: BindingResource::StorageTexture {
                    image: InputPin::new(output_of(3)),
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    access: BindingAccess::Write(mode),
                },
            }],
            workgroup_count_x: InputPin::new(one),
            workgroup_count_y: None,
            workgroup_count_z: None,
        })), // 5
    ];
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(module_with_image_state(
            Function {
                operations,
                constants: pool.constants,
                variables_read: pool.variables_read,
                parameters: BTreeMap::from([(0, render_size_parameter())]),
                outputs: vec![FunctionOutput::untyped(output_of(5))],
                variables: vec![],
                states: BTreeMap::new(),
            },
            StateId(7),
        ))
        .unwrap();
    // Released to the free list painted green: the target's next acquire.
    {
        let spec = uninitialized_image_spec(
            size(),
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::STORAGE_BINDING,
            runtime.gpu().device.features(),
        );
        let seeded = runtime.acquire_texture(&spec).unwrap();
        let green = [0, 255, 0, 255].repeat(size().pixels_count() as usize);
        runtime
            .with_frame(|ctx| {
                ctx.frame
                    .write_texture(&seeded, &green, 4 * size().width(), size())
            })
            .unwrap();
    }
    let mut blackboard = Blackboard::default();
    let output = step_and_render(&mut runtime, &mut simulation, &mut blackboard);
    runtime
        .to_cpu_image_rgba8(&output)
        .unwrap()
        .get_pixel(0, 1)
        .0
}

const FIRST_PIXEL_WGSL: &str = r"
@group(0) @binding(0) var image: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(1)
fn main() {
    textureStore(image, vec2u(0u, 0u), vec4f(1.0, 0.0, 0.0, 1.0));
}
";
