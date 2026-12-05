//! Compute passes writing what they bind: two dispatches accumulating into one
//! storage buffer, then one drawing it into an image; a buffer state
//! accumulating across steps; a target held elsewhere written fresh or into a
//! copy.

use super::*;
use crate::operations::{
    BindGroupLayoutDesc, Binding, BindingAccess, BindingLocation, BindingResource,
    OpBindGroupLayout, OpComputePass, OpComputePipeline, OpCountFromInteger, OpGrowBuffer,
    OpReadBack, OpUninitializedBuffer, OpUninitializedImage, OpZeroedBuffer,
    uninitialized_image_spec,
};
use crate::{Counter, OpOutcome, OpProfiler, OperationKind};
use std::num::NonZeroUsize;

const VALUE_COUNT: i64 = 4;

/// The second dispatch adds to the first values the value `count` says:
/// changed between two frames, the second frame shows what a simulation
/// starting with it shows - the second dispatch accumulates onto what the
/// first wrote this frame, never onto what it wrote itself last frame.
#[test]
fn changing_the_second_of_two_accumulating_dispatches_gives_what_a_cold_run_gives() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(accumulating_executable()).unwrap();
    set_int(&mut simulation, "count", 1);
    let first = pixels_of_a_frame(&mut runtime, &mut simulation);
    set_int(&mut simulation, "count", 2);
    let second = pixels_of_a_frame(&mut runtime, &mut simulation);

    let mut cold_simulation = runtime.instantiate(accumulating_executable()).unwrap();
    set_int(&mut cold_simulation, "count", 2);
    let cold = pixels_of_a_frame(&mut runtime, &mut cold_simulation);

    assert_eq!(second, cold);
    // Both dispatches added to value 0, only the first to value 3; the second
    // reached value 1 only once `count` was 2.
    assert!(first[0] > first[1]);
    assert_eq!(first[1], first[3]);
    assert_eq!(second[0], second[1]);
    assert!(second[1] > second[3]);
}

/// Ops: the count of values (3), `ZeroedBuffer` (4), the count of `count`
/// (5), a pass adding 1 to every value (6), the same pass adding 1 to the
/// first `count` values (7), and a pass drawing value N into the red of
/// pixel (N, 0) (12).
fn accumulating_executable() -> Arc<Executable> {
    let mut pool = Pool::default();
    let render_size = Operand::Parameter(0);
    let value_count = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
    let count = stored(&mut pool, "count", DataType::INTEGER);
    let mut operations = vec![
        compute_shader(ADD_ONE_WGSL),        // 0
        layout(vec![storage_buffer(false)]), // 1
        pipeline(0, 1),                      // 2
        count_of(value_count),               // 3
        Operation::ZeroedBuffer(OpZeroedBuffer {
            element: Encoding::Number(FloatWidth::F32),
            length: BufferLength::Count(InputPin::new(output_of(3))),
        }), // 4
        count_of(count),                     // 5
        add_one(output_of(4), output_of(3)), // 6
        add_one(output_of(6), output_of(5)), // 7
    ];
    operations.extend(draw(8, output_of(7), render_size, output_of(3))); // 8 to 12
    executable_of(DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(12))],
        states: BTreeMap::new(),
    })
}

/// `integer` as a count of invocations.
fn count_of(integer: Operand) -> Operation {
    Operation::CountFromInteger(OpCountFromInteger {
        integer: InputPin::new(integer),
        fed_pin: "count".to_owned(),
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
/// `render_size`, and the pass drawing (`first + 4`, the image), one
/// invocation per value of `value_count`, a count.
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
            encoding: EncodingSource::Fixed(Encoding::SRGB_U8_STRAIGHT),
            extra_usage: wgpu::TextureUsages::STORAGE_BINDING,
            size: InputPin::new(render_size),
        }), // first + 3
        Operation::ComputePass(Box::new(OpComputePass {
            pipeline: InputPin::new(output_of(first + 2)),
            bindings: vec![
                Binding {
                    location: location(0),
                    resource: BindingResource::StorageBuffer {
                        buffer: InputPin::new(values),
                        element: Encoding::Number(FloatWidth::F32),
                        access: BindingAccess::Read,
                        counted_by: None,
                        length_read: false,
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
            invocation_count_x: InputPin::new(value_count),
            invocation_count_y: None,
            invocation_count_z: None,
            workgroup_size: [1, 1, 1],
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        })), // first + 4
    ]
}

/// Each step adds one to every value the buffer state held the step before:
/// after N steps, every value is N, which each frame draws.
#[test]
fn a_buffer_state_accumulates_across_steps() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(buffer_state_executable()).unwrap();
    let reds: Vec<u8> = (0..3)
        .map(|_| pixels_of_a_frame(&mut runtime, &mut simulation)[0])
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
    let mut simulation = runtime.instantiate(buffer_state_executable()).unwrap();
    let mut profiler = OpProfiler::new();
    profiled_step(&mut runtime, &mut simulation, &mut profiler);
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
        let mut simulation = runtime.instantiate(buffer_state_executable()).unwrap();
        (0..3)
            .map(|_| pixels_of_a_frame_exported_at(runtime, &mut simulation, export_size))
            .collect::<Vec<_>>()
    };
    let without_export = shown(&mut runtime, None);
    let with_export = shown(&mut runtime, Some(ImageSize::new(8, 8).unwrap()));
    assert_eq!(with_export, without_export);
}

/// Ops: `ADD_ONE_WGSL`'s pipeline (0 to 2), the state's value a step ago (3),
/// the count of values (4), one added to each value (5), written as its next
/// value (6), and drawn as in `accumulating_executable` (7 to 11). The state
/// starts zeroed.
fn buffer_state_executable() -> Arc<Executable> {
    const STATE: StateId = StateId(0);
    let mut functions = ExecutableBuilder::new();
    let zeroed = {
        let mut pool = Pool::default();
        let length = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
        functions
            .add(DataFunctionCode {
                operations: vec![
                    count_of(length),
                    Operation::ZeroedBuffer(OpZeroedBuffer {
                        element: Encoding::Number(FloatWidth::F32),
                        length: BufferLength::Count(InputPin::new(output_of(0))),
                    }),
                ],
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::new(),
                outputs: vec![DataFunctionOutput::untyped(output_of(1))],
                ..DataFunctionCode::default()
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
            seed_arguments: Vec::new(),
            id: STATE,
            steps_ago: InputPin::new(steps_ago),
            roles: ForwardedRoles::default(),
        }), // 3
        count_of(value_count),               // 4
        add_one(output_of(3), output_of(4)), // 5
        Operation::StateWrite(OpStateWrite {
            seed_arguments: Vec::new(),
            id: STATE,
            next: UntypedInputPin { from: output_of(5) },
        }), // 6
    ];
    operations.extend(draw(7, output_of(5), render_size, output_of(4))); // 7 to 11
    let entry = DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(11))],
        states: BTreeMap::from([(
            STATE,
            StateDeclaration {
                data_type: DataType::NUMBER_BUFFER,
                history_depth: NonZeroUsize::MIN,
                seed: zeroed,
                seeded_together_with: Vec::new(),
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
        code: code.to_owned(),
        language: ShaderLanguage::Wgsl,
        stage: ShaderStage::Compute,
        entry_point: "main".to_owned(),
    })
}

/// A group-0 layout of `types`, at bindings 0, 1, ...
fn layout(types: Vec<wgpu::BindingType>) -> Operation {
    Operation::BindGroupLayout(OpBindGroupLayout {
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
        compute_shader: InputPin::new(output_of(shader)),
        bind_group_layouts: vec![Some(InputPin::new(output_of(layout)))],
    })
}

/// `ADD_ONE_WGSL` (pipeline 2) over the first `count` of `values`.
fn add_one(values: Operand, count: Operand) -> Operation {
    add_one_with(output_of(2), values, count)
}

/// `ADD_ONE_WGSL`, whose pipeline is `pipeline`, over the first `count` of
/// `values`.
fn add_one_with(pipeline: Operand, values: Operand, count: Operand) -> Operation {
    Operation::ComputePass(Box::new(OpComputePass {
        pipeline: InputPin::new(pipeline),
        bindings: vec![Binding {
            location: location(0),
            resource: BindingResource::StorageBuffer {
                buffer: InputPin::new(values),
                element: Encoding::Number(FloatWidth::F32),
                access: BindingAccess::Write(WriteMode::Update),
                counted_by: None,
                length_read: false,
            },
        }],
        invocation_count_x: InputPin::new(count),
        invocation_count_y: None,
        invocation_count_z: None,
        workgroup_size: [1, 1, 1],
        workgroups_past_limit: WorkgroupsPastLimit::Refused,
    }))
}

/// The red of the first row's pixels after one frame: value N, a quarter per
/// unit, at pixel N.
fn pixels_of_a_frame(runtime: &mut Runtime, simulation: &mut Simulation) -> Vec<u8> {
    pixels_of_a_frame_exported_at(runtime, simulation, None)
}

/// `pixels_of_a_frame`, with an export at `export_size`, if any, rendered
/// between the frame's step and its render.
fn pixels_of_a_frame_exported_at(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    export_size: Option<ImageSize>,
) -> Vec<u8> {
    step(runtime, simulation);
    if let Some(export_size) = export_size {
        render_at(runtime, simulation, export_size);
    }
    let output = render_at(runtime, simulation, size());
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
            encoding: EncodingSource::Fixed(Encoding::SRGB_U8_STRAIGHT),
            extra_usage: wgpu::TextureUsages::STORAGE_BINDING,
            size: InputPin::new(render_size),
        }), // 3
        Operation::StateWrite(OpStateWrite {
            seed_arguments: Vec::new(),
            id: StateId(7),
            next: UntypedInputPin { from: output_of(3) },
        }), // 4
        count_of(one),                    // 5
        Operation::ComputePass(Box::new(OpComputePass {
            pipeline: InputPin::new(output_of(2)),
            bindings: vec![Binding {
                location: location(0),
                resource: BindingResource::StorageTexture {
                    image: InputPin::new(output_of(3)),
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    access: BindingAccess::Write(mode),
                },
            }],
            invocation_count_x: InputPin::new(output_of(5)),
            invocation_count_y: None,
            invocation_count_z: None,
            workgroup_size: [1, 1, 1],
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        })), // 6
    ];
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_with_image_state(
            DataFunctionCode {
                operations,
                constants: pool.constants,
                stored_reads: pool.stored_reads,
                parameters: BTreeMap::from([(0, render_size_parameter())]),
                outputs: vec![DataFunctionOutput::untyped(output_of(6))],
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
    let output = step_and_render(&mut runtime, &mut simulation);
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

/// A dispatch counted on the GPU runs indirectly: the first pass appends
/// one element per invocation, into a buffer of 8, through an atomic; the
/// second runs that count in workgroups of 4 - five of them in two
/// workgroups, eight invocations launched, of which the shader, binding the
/// count, lets five through; a whole number of workgroups launches no more
/// than the count; none launches nothing. Both counts are read back.
#[test]
fn a_dispatch_counted_on_the_gpu_runs_its_counted_invocations() {
    for (appended, launched) in [(5, 8), (8, 8), (0, 0)] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(counted_dispatch_executable(appended))
            .unwrap();
        step(&mut runtime, &mut simulation);
        let outputs = runtime
            .render::<Await>(&simulation, &roles_at(size()), None)
            .unwrap()
            .into_done()
            .unwrap();
        let counts: Vec<i64> = outputs
            .into_iter()
            .map(|output| match output {
                Data::Option(Some(count)) => match *count {
                    Data::Value(Value::Integer(IntegerValue(count))) => count,
                    other => panic!("not a count read back: {other:?}"),
                },
                other => panic!("nothing read back: {other:?}"),
            })
            .collect();
        assert_eq!(counts, [appended, launched], "{appended} appended");
    }
}

/// A dispatch by a count on the GPU that bounds no buffer is refused: its
/// workgroups would be bounded by nothing, and past the GPU's limit an
/// indirect dispatch silently runs none.
#[test]
fn a_dispatch_by_a_count_bounding_no_buffer_is_refused() {
    let mut pool = Pool::default();
    let zero = constant(&mut pool, Value::Integer(IntegerValue(0)));
    let one = constant(&mut pool, Value::Integer(IntegerValue(1)));
    let operations = vec![
        compute_shader(APPEND_ALONE_WGSL),   // 0
        layout(vec![storage_buffer(false)]), // 1
        pipeline(0, 1),                      // 2
        count_of(zero),                      // 3
        count_of(one),                       // 4
        // Dispatched, so its count is only known on the GPU.
        Operation::ComputePass(Box::new(OpComputePass {
            pipeline: InputPin::new(output_of(2)),
            bindings: vec![count_binding(0, output_of(3), WRITTEN)],
            invocation_count_x: InputPin::new(output_of(4)),
            invocation_count_y: None,
            invocation_count_z: None,
            workgroup_size: [1, 1, 1],
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        })), // 5
        compute_shader(BOUNDED_WGSL), // 6
        layout(vec![
            storage_buffer(true),
            storage_buffer(false),
            storage_buffer(false),
        ]), // 7
        pipeline(6, 7),               // 8
        bounded_pass(8, output_of(5), output_of(3)), // 9
        read_back(output_of(9)),      // 10
    ];
    let executable = executable_of(DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(10))],
        states: BTreeMap::new(),
    });
    let mut runtime = Runtime::new_headless().unwrap();
    // Refused by the warm-up already, or else by the first step.
    let refused = runtime.instantiate(executable).and_then(|mut simulation| {
        runtime
            .step::<Await>(&mut simulation, &roles_at(size()), None)
            .map(|_| ())
    });
    assert!(refused.is_err());
}

const WRITTEN: BindingAccess = BindingAccess::Write(WriteMode::Update);

/// The count `count` bound at `binding_index`.
fn count_binding(binding_index: u32, count: Operand, access: BindingAccess) -> Binding {
    Binding {
        location: location(binding_index),
        resource: BindingResource::Count {
            count: InputPin::new(count),
            access,
            bounded_by: None,
        },
    }
}

/// `BOUNDED_WGSL` (pipeline `pipeline`) dispatched by `count`, counting into
/// two copies of `zero`: the invocations it ran, then those it launched.
fn bounded_pass(pipeline: usize, count: Operand, zero: Operand) -> Operation {
    Operation::ComputePass(Box::new(OpComputePass {
        pipeline: InputPin::new(output_of(pipeline)),
        bindings: vec![
            count_binding(0, count, BindingAccess::Read),
            count_binding(1, zero, WRITTEN),
            count_binding(2, zero, WRITTEN),
        ],
        invocation_count_x: InputPin::new(count),
        invocation_count_y: None,
        invocation_count_z: None,
        workgroup_size: [4, 1, 1],
        workgroups_past_limit: WorkgroupsPastLimit::Refused,
    }))
}

/// `appended` elements appended into a buffer of 8, their count dispatching
/// `BOUNDED_WGSL`: what it ran and launched, read back.
fn counted_dispatch_executable(appended: i64) -> Arc<Executable> {
    let mut pool = Pool::default();
    let zero = constant(&mut pool, Value::Integer(IntegerValue(0)));
    let appended = constant(&mut pool, Value::Integer(IntegerValue(appended)));
    let eight = constant(&mut pool, Value::Integer(IntegerValue(8)));
    let operations = vec![
        compute_shader(APPEND_WGSL),                                // 0
        layout(vec![storage_buffer(false), storage_buffer(false)]), // 1
        pipeline(0, 1),                                             // 2
        count_of(zero),                                             // 3
        count_of(appended),                                         // 4
        count_of(eight),                                            // 5
        Operation::ZeroedBuffer(OpZeroedBuffer {
            element: Encoding::Number(FloatWidth::F32),
            length: BufferLength::Count(InputPin::new(output_of(5))),
        }), // 6
        Operation::ComputePass(Box::new(OpComputePass {
            pipeline: InputPin::new(output_of(2)),
            bindings: vec![
                count_binding(0, output_of(3), WRITTEN),
                Binding {
                    location: location(1),
                    resource: BindingResource::StorageBuffer {
                        buffer: InputPin::new(output_of(6)),
                        element: Encoding::Number(FloatWidth::F32),
                        access: WRITTEN,
                        counted_by: Some(location(0)),
                        length_read: false,
                    },
                },
            ],
            invocation_count_x: InputPin::new(output_of(4)),
            invocation_count_y: None,
            invocation_count_z: None,
            workgroup_size: [1, 1, 1],
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        })), // 7
        compute_shader(BOUNDED_WGSL),                               // 8
        layout(vec![
            storage_buffer(true),
            storage_buffer(false),
            storage_buffer(false),
        ]), // 9
        pipeline(8, 9),                                             // 10
        bounded_pass(10, output_of(7), output_of(3)),               // 11
        read_back(output_of(11)),                                   // 12
        read_back(Operand::Op {
            op: OpIndex(11),
            output: 1,
        }), // 13
    ];
    executable_of(DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![
            DataFunctionOutput::untyped(output_of(12)),
            DataFunctionOutput::untyped(output_of(13)),
        ],
        states: BTreeMap::new(),
    })
}

/// `count`, a count, read back as an integer.
fn read_back(count: Operand) -> Operation {
    Operation::ReadBack(OpReadBack {
        data: vec![UntypedInputPin { from: count }],
    })
}

const APPEND_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> appended: atomic<u32>;
@group(0) @binding(1) var<storage, read_write> values: array<f32>;

@compute @workgroup_size(1)
fn main() {
    values[atomicAdd(&appended, 1u)] = 1.0;
}
";

const APPEND_ALONE_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> appended: atomic<u32>;

@compute @workgroup_size(1)
fn main() {
    atomicAdd(&appended, 1u);
}
";

const BOUNDED_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> count: u32;
@group(0) @binding(1) var<storage, read_write> ran: atomic<u32>;
@group(0) @binding(2) var<storage, read_write> launched: atomic<u32>;

@compute @workgroup_size(4)
fn main(@builtin(global_invocation_id) id: vec3u) {
    atomicAdd(&launched, 1u);
    if id.x < count {
        atomicAdd(&ran, 1u);
    }
}
";

/// A count a pass writes counting no buffer, bounded by a buffer of 8 it
/// reads, dispatches the next pass by it; that pass writes as many elements
/// as the count it reads, which counts the buffer it writes: read back, it
/// holds the five elements written, not the three slots past them.
#[test]
fn a_count_bounded_by_a_buffer_counts_the_buffer_a_reader_of_it_writes() {
    let mut pool = Pool::default();
    let zero = constant(&mut pool, Value::Integer(IntegerValue(0)));
    let five = constant(&mut pool, Value::Integer(IntegerValue(5)));
    let eight = constant(&mut pool, Value::Integer(IntegerValue(8)));
    let operations = vec![
        compute_shader(COUNT_BOUNDED_WGSL),                        // 0
        layout(vec![storage_buffer(false), storage_buffer(true)]), // 1
        pipeline(0, 1),                                            // 2
        count_of(zero),                                            // 3
        count_of(five),                                            // 4
        count_of(eight),                                           // 5
        Operation::ZeroedBuffer(OpZeroedBuffer {
            element: Encoding::Number(FloatWidth::F32),
            length: BufferLength::Count(InputPin::new(output_of(5))),
        }), // 6
        Operation::ComputePass(Box::new(OpComputePass {
            pipeline: InputPin::new(output_of(2)),
            bindings: vec![
                Binding {
                    location: location(0),
                    resource: BindingResource::Count {
                        count: InputPin::new(output_of(3)),
                        access: WRITTEN,
                        bounded_by: Some(location(1)),
                    },
                },
                values_binding(1, output_of(6), BindingAccess::Read, None, true),
            ],
            invocation_count_x: InputPin::new(output_of(4)),
            invocation_count_y: None,
            invocation_count_z: None,
            workgroup_size: [1, 1, 1],
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        })), // 7
        compute_shader(WRITE_COUNTED_WGSL),                        // 8
        layout(vec![storage_buffer(true), storage_buffer(false)]), // 9
        pipeline(8, 9),                                            // 10
        Operation::ComputePass(Box::new(OpComputePass {
            pipeline: InputPin::new(output_of(10)),
            bindings: vec![
                count_binding(0, output_of(7), BindingAccess::Read),
                values_binding(1, output_of(6), WRITTEN, Some(location(0)), false),
            ],
            invocation_count_x: InputPin::new(output_of(7)),
            invocation_count_y: None,
            invocation_count_z: None,
            workgroup_size: [4, 1, 1],
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        })), // 11
        Operation::ReadBack(OpReadBack {
            data: vec![UntypedInputPin {
                from: output_of(11),
            }],
        }), // 12
    ];
    let executable = executable_of(DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(12))],
        states: BTreeMap::new(),
    });
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(executable).unwrap();
    step(&mut runtime, &mut simulation);
    let outputs = runtime
        .render::<Await>(&simulation, &roles_at(size()), None)
        .unwrap()
        .into_done()
        .unwrap();
    let [Data::Option(Some(values))] = &outputs[..] else {
        panic!("nothing read back: {outputs:?}");
    };
    let Data::Buffer(values) = &**values else {
        panic!("not a buffer read back: {values:?}");
    };
    assert_eq!(values.elements::<f32>().unwrap(), [1.0; 5]);
}

/// The buffer of numbers `buffer` bound at `binding_index`, by a shader
/// reading its length or not.
fn values_binding(
    binding_index: u32,
    buffer: Operand,
    access: BindingAccess,
    counted_by: Option<BindingLocation>,
    length_read: bool,
) -> Binding {
    Binding {
        location: location(binding_index),
        resource: BindingResource::StorageBuffer {
            buffer: InputPin::new(buffer),
            element: Encoding::Number(FloatWidth::F32),
            access,
            counted_by,
            length_read,
        },
    }
}

const COUNT_BOUNDED_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> appended: atomic<u32>;
@group(0) @binding(1) var<storage, read> slots: array<f32>;

@compute @workgroup_size(1)
fn main() {
    if arrayLength(&slots) > 0u {
        atomicAdd(&appended, 1u);
    }
}
";

const WRITE_COUNTED_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> count: u32;
@group(0) @binding(1) var<storage, read_write> values: array<f32>;

@compute @workgroup_size(4)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x < count {
        values[id.x] = 1.0;
    }
}
";

/// A pass whose shader reads the length of the empty buffer it writes, which
/// the buffer's binding gets wrong: dispatched by a known count of 0, it runs
/// nothing and outputs the buffer, still empty; by a count past 0, it is
/// refused.
#[test]
fn an_empty_buffer_whose_length_is_read_is_refused_only_to_a_pass_that_runs() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(length_reading_executable(0)).unwrap();
    step(&mut runtime, &mut simulation);
    let outputs = runtime
        .render::<Await>(&simulation, &roles_at(size()), None)
        .unwrap()
        .into_done()
        .unwrap();
    let [Data::Option(Some(values))] = &outputs[..] else {
        panic!("nothing read back: {outputs:?}");
    };
    let Data::Buffer(values) = &**values else {
        panic!("not a buffer read back: {values:?}");
    };
    assert!(values.elements::<f32>().unwrap().is_empty());

    // Refused by the warm-up already, or else by the first step.
    let refused = runtime
        .instantiate(length_reading_executable(1))
        .and_then(|mut simulation| {
            runtime
                .step::<Await>(&mut simulation, &roles_at(size()), None)
                .map(|_| ())
        });
    assert!(refused.is_err());
}

/// An empty buffer written by `LENGTH_READING_WGSL`, dispatched by
/// `invocations`, read back.
fn length_reading_executable(invocations: i64) -> Arc<Executable> {
    let mut pool = Pool::default();
    let zero = constant(&mut pool, Value::Integer(IntegerValue(0)));
    let invocations = constant(&mut pool, Value::Integer(IntegerValue(invocations)));
    let operations = vec![
        compute_shader(LENGTH_READING_WGSL), // 0
        layout(vec![storage_buffer(false)]), // 1
        pipeline(0, 1),                      // 2
        count_of(zero),                      // 3
        count_of(invocations),               // 4
        Operation::ZeroedBuffer(OpZeroedBuffer {
            element: Encoding::Number(FloatWidth::F32),
            length: BufferLength::Count(InputPin::new(output_of(3))),
        }), // 5
        Operation::ComputePass(Box::new(OpComputePass {
            pipeline: InputPin::new(output_of(2)),
            bindings: vec![values_binding(0, output_of(5), WRITTEN, None, true)],
            invocation_count_x: InputPin::new(output_of(4)),
            invocation_count_y: None,
            invocation_count_z: None,
            workgroup_size: [1, 1, 1],
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        })), // 6
        Operation::ReadBack(OpReadBack {
            data: vec![UntypedInputPin { from: output_of(6) }],
        }), // 7
    ];
    executable_of(DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(7))],
        states: BTreeMap::new(),
    })
}

const LENGTH_READING_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> values: array<f32>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&values) {
        values[id.x] = 1.0;
    }
}
";

/// A pass dispatched by a count of 0 runs nothing, so it passes the buffer
/// it would write on as it arrived: a buffer the readback also holds is not
/// copied for a write that never happens.
#[test]
fn a_pass_dispatched_by_a_count_of_0_passes_its_written_input_on_uncopied() {
    let mut runtime = Runtime::new_headless().unwrap();
    // A constant graph: it may run as soon as it is instantiated.
    let (counted, outputs) = counted(&mut runtime, |runtime| {
        let mut simulation = runtime
            .instantiate(dispatched_by_zero_executable())
            .unwrap();
        step(runtime, &mut simulation);
        runtime
            .render::<Await>(&simulation, &roles_at(size()), None)
            .unwrap()
            .into_done()
            .unwrap()
    });
    assert_eq!(counted.get(Counter::BufferCopies), 0);
    let [Data::Option(Some(shared)), Data::Option(Some(passed_on))] = &outputs[..] else {
        panic!("not two buffers read back: {outputs:?}");
    };
    let (Data::Buffer(shared), Data::Buffer(passed_on)) = (&**shared, &**passed_on) else {
        panic!("not buffers read back: {outputs:?}");
    };
    assert_eq!(shared.elements::<f32>().unwrap(), [0.0; 4]);
    assert_eq!(passed_on.elements::<f32>().unwrap(), [0.0; 4]);
}

/// `VALUE_COUNT` zeros (op 4), written by `ADD_ONE_WGSL` dispatched by a
/// count of 0 (op 6), then both read back (ops 7 and 8): the zeros are still
/// read when the pass takes them.
fn dispatched_by_zero_executable() -> Arc<Executable> {
    let mut pool = Pool::default();
    let value_count = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
    let zero = constant(&mut pool, Value::Integer(IntegerValue(0)));
    let read_back = |from: usize| {
        Operation::ReadBack(OpReadBack {
            data: vec![UntypedInputPin {
                from: output_of(from),
            }],
        })
    };
    let operations = vec![
        compute_shader(ADD_ONE_WGSL),        // 0
        layout(vec![storage_buffer(false)]), // 1
        pipeline(0, 1),                      // 2
        count_of(value_count),               // 3
        Operation::ZeroedBuffer(OpZeroedBuffer {
            element: Encoding::Number(FloatWidth::F32),
            length: BufferLength::Count(InputPin::new(output_of(3))),
        }), // 4
        count_of(zero),                      // 5
        add_one(output_of(4), output_of(5)), // 6
        read_back(4),                        // 7
        read_back(6),                        // 8
    ];
    executable_of(DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![
            DataFunctionOutput::untyped(output_of(7)),
            DataFunctionOutput::untyped(output_of(8)),
        ],
        states: BTreeMap::new(),
    })
}

/// A buffer state's lent entry grown - passed through, already big enough -
/// then written by one pass, then the next, each in place, the store keeping
/// none of them: no copy. A step failing after the first pass took the entry
/// starts the call again, every state of it seeded anew, rather than leaving
/// the buffer state reseeded and the witness, written that step, gone on.
#[test]
fn a_lent_entry_grown_then_passed_through_two_passes_is_written_in_place() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(lending_chain_executable()).unwrap();
    let mut frame = |runtime: &mut Runtime, invocations: i64| {
        set_int(&mut simulation, "invocations", invocations);
        let (counted, stepped) = counted(runtime, |runtime| {
            runtime
                .step::<Await>(&mut simulation, &roles_at(size()), None)
                .and_then(|stepped| stepped.into_done())
        });
        stepped?;
        let outputs = runtime
            .render::<Await>(&simulation, &roles_at(size()), None)?
            .into_done()?;
        let [
            Data::Option(Some(values)),
            Data::Value(Value::Number(NumberValue(witness))),
        ] = &outputs[..]
        else {
            panic!("not a buffer read back and a number: {outputs:?}");
        };
        let Data::Buffer(values) = &**values else {
            panic!("not a buffer read back: {values:?}");
        };
        Ok::<_, Error>((values.elements::<f32>()?.to_vec(), *witness, counted))
    };
    let (values, witness, _) = frame(&mut runtime, VALUE_COUNT).unwrap();
    assert_eq!((values, witness), (vec![2.0; 4], 1.0));
    let (values, witness, counted) = frame(&mut runtime, VALUE_COUNT).unwrap();
    assert_eq!((values, witness), (vec![4.0; 4], 2.0));
    assert_eq!(counted.get(Counter::BufferCopies), 0);
    assert_eq!(counted.get(Counter::InPlaceWrites), 2);
    // The second pass's count fails, after the first pass took the entry.
    assert!(frame(&mut runtime, -1).is_err());
    let (values, witness, _) = frame(&mut runtime, VALUE_COUNT).unwrap();
    assert_eq!((values, witness), (vec![2.0; 4], 1.0));
}

/// A buffer state of `VALUE_COUNT` zeros read 1 step ago (op 6), grown to as
/// many (op 8), plus one by `ADD_ONE_WGSL` (op 9), plus one again over the
/// stored `invocations` of them (op 11) and written (op 12), read back 0 steps
/// ago (op 14). A number state, the witness, counts the steps (ops 0 to 2),
/// written before the passes run, shown 0 steps ago (op 15).
fn lending_chain_executable() -> Arc<Executable> {
    const VALUES: StateId = StateId(0);
    const WITNESS: StateId = StateId(1);
    let mut functions = ExecutableBuilder::new();
    let zeroed = {
        let mut pool = Pool::default();
        let length = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
        functions
            .add(DataFunctionCode {
                operations: vec![
                    count_of(length),
                    Operation::ZeroedBuffer(OpZeroedBuffer {
                        element: Encoding::Number(FloatWidth::F32),
                        length: BufferLength::Count(InputPin::new(output_of(0))),
                    }),
                ],
                constants: pool.constants,
                outputs: vec![DataFunctionOutput::untyped(output_of(1))],
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let zero = {
        let mut pool = Pool::default();
        let zero = constant(&mut pool, Value::Number(NumberValue(0.0)));
        functions
            .add(DataFunctionCode {
                outputs: vec![DataFunctionOutput::untyped(zero)],
                constants: pool.constants,
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let mut pool = Pool::default();
    let read = |pool: &mut Pool, id: StateId, steps_ago: i64| {
        Operation::StateRead(OpStateRead {
            id,
            steps_ago: InputPin::new(constant(pool, Value::Integer(IntegerValue(steps_ago)))),
            seed_arguments: Vec::new(),
            roles: ForwardedRoles::default(),
        })
    };
    let write = |id: StateId, next: Operand| {
        Operation::StateWrite(OpStateWrite {
            id,
            next: UntypedInputPin { from: next },
            seed_arguments: Vec::new(),
        })
    };
    let value_count = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
    let invocations = stored(&mut pool, "invocations", DataType::INTEGER);
    let operations = vec![
        read(&mut pool, WITNESS, 1), // 0
        Operation::MathExpression(OpMathExpression {
            segments: bake_template("{x} + 1", &["x"]).unwrap(),
            inputs: vec![InputPin::new(output_of(0))],
        }), // 1
        write(WITNESS, output_of(1)), // 2
        compute_shader(ADD_ONE_WGSL), // 3
        layout(vec![storage_buffer(false)]), // 4
        pipeline(3, 4),              // 5
        read(&mut pool, VALUES, 1),  // 6
        count_of(value_count),       // 7
        Operation::GrowBuffer(OpGrowBuffer {
            buffer: InputPin::new(output_of(6)),
            capacity: InputPin::new(output_of(7)),
        }), // 8
        add_one_with(output_of(5), output_of(8), output_of(7)), // 9
        count_of(invocations),       // 10
        add_one_with(output_of(5), output_of(9), output_of(10)), // 11
        write(VALUES, output_of(11)), // 12
        read(&mut pool, VALUES, 0),  // 13
        Operation::ReadBack(OpReadBack {
            data: vec![UntypedInputPin {
                from: output_of(13),
            }],
        }), // 14
        read(&mut pool, WITNESS, 0), // 15
    ];
    let mut entry = DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: vec![
            DataFunctionOutput::untyped(output_of(14)),
            DataFunctionOutput::untyped(output_of(15)),
        ],
        ..DataFunctionCode::default()
    };
    entry.states.insert(
        VALUES,
        StateDeclaration {
            data_type: DataType::NUMBER_BUFFER,
            history_depth: NonZeroUsize::MIN,
            seed: zeroed,
            seeded_together_with: Vec::new(),
        },
    );
    entry.states.insert(
        WITNESS,
        StateDeclaration {
            data_type: DataType::NUMBER,
            history_depth: NonZeroUsize::MIN,
            seed: zero,
            seeded_together_with: Vec::new(),
        },
    );
    Arc::new(functions.finish(entry).unwrap())
}

/// A fresh buffer made like one that stays the same from step to step, written
/// by a pass that runs every step: a fresh allocation each step, which the
/// store never keeps, so the pass writes it in place rather than a copy.
#[test]
fn a_fresh_buffer_like_an_unchanging_one_is_written_in_place_every_step() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(fresh_copy_executable()).unwrap();
    let (values, _) = stepped_buffer(&mut runtime, &mut simulation);
    assert_eq!(values, [1.0; 4]);
    let (values, counted) = stepped_buffer(&mut runtime, &mut simulation);
    assert_eq!(values, [2.0; 4]);
    assert_eq!(counted.get(Counter::BufferCopies), 0);
}

/// One step counted, then the render reading back its one buffer.
fn stepped_buffer(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
) -> (Vec<f32>, crate::CounterSnapshot) {
    let (counted, ()) = counted(runtime, |runtime| step(runtime, simulation));
    let outputs = runtime
        .render::<Await>(simulation, &roles_at(size()), None)
        .unwrap()
        .into_done()
        .unwrap();
    let [Data::Option(Some(values))] = &outputs[..] else {
        panic!("nothing read back: {outputs:?}");
    };
    let Data::Buffer(values) = &**values else {
        panic!("not a buffer read back: {values:?}");
    };
    (values.elements::<f32>().unwrap().to_vec(), counted)
}

/// A pass filling a fresh buffer, then one writing it in place, keyed by a
/// stored value the first does not read: the first's key moves with every
/// step, so the store keeping its output would never find it again, and only
/// make the second copy it every step.
#[test]
fn a_pass_filling_a_fresh_buffer_hands_it_to_the_pass_writing_it() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(filled_fresh_executable()).unwrap();
    set_int(&mut simulation, "invocations", VALUE_COUNT);
    let (values, _) = stepped_buffer(&mut runtime, &mut simulation);
    assert_eq!(values, [2.0; 4]);
    let (values, counted) = stepped_buffer(&mut runtime, &mut simulation);
    assert_eq!(values, [2.0; 4]);
    assert_eq!(counted.get(Counter::BufferCopies), 0);
}

/// A fresh buffer (op 7) filled with ones by `ONES_WGSL` (op 8), plus one by
/// `ADD_ONE_WGSL` over the stored `invocations` of them (op 10), written to a
/// state (op 11), read back 0 steps ago (op 13).
fn filled_fresh_executable() -> Arc<Executable> {
    const VALUES: StateId = StateId(0);
    let mut functions = ExecutableBuilder::new();
    let seed = {
        let mut pool = Pool::default();
        let length = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
        functions
            .add(DataFunctionCode {
                operations: vec![
                    count_of(length),
                    Operation::ZeroedBuffer(OpZeroedBuffer {
                        element: Encoding::Number(FloatWidth::F32),
                        length: BufferLength::Count(InputPin::new(output_of(0))),
                    }),
                ],
                constants: pool.constants,
                outputs: vec![DataFunctionOutput::untyped(output_of(1))],
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let mut pool = Pool::default();
    let value_count = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
    let invocations = stored(&mut pool, "invocations", DataType::INTEGER);
    let zero = constant(&mut pool, Value::Integer(IntegerValue(0)));
    let operations = vec![
        compute_shader(ADD_ONE_WGSL),        // 0
        layout(vec![storage_buffer(false)]), // 1
        pipeline(0, 1),                      // 2
        compute_shader(ONES_WGSL),           // 3
        layout(vec![storage_buffer(false)]), // 4
        pipeline(3, 4),                      // 5
        count_of(value_count),               // 6
        Operation::UninitializedBuffer(OpUninitializedBuffer {
            element: Encoding::Number(FloatWidth::F32),
            length: BufferLength::Count(InputPin::new(output_of(6))),
        }), // 7
        add_one_with(output_of(5), output_of(7), output_of(6)), // 8
        count_of(invocations),               // 9
        add_one_with(output_of(2), output_of(8), output_of(9)), // 10
        Operation::StateWrite(OpStateWrite {
            id: VALUES,
            next: UntypedInputPin {
                from: output_of(10),
            },
            seed_arguments: Vec::new(),
        }), // 11
        Operation::StateRead(OpStateRead {
            id: VALUES,
            steps_ago: InputPin::new(zero),
            seed_arguments: Vec::new(),
            roles: ForwardedRoles::default(),
        }), // 12
        Operation::ReadBack(OpReadBack {
            data: vec![UntypedInputPin {
                from: output_of(12),
            }],
        }), // 13
    ];
    let entry = DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: vec![DataFunctionOutput::untyped(output_of(13))],
        states: BTreeMap::from([(
            VALUES,
            StateDeclaration {
                data_type: DataType::NUMBER_BUFFER,
                history_depth: NonZeroUsize::MIN,
                seed,
                seeded_together_with: Vec::new(),
            },
        )]),
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

const ONES_WGSL: &str = r"
@group(0) @binding(0) var<storage, read_write> values: array<f32>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    values[id.x] = 1.0;
}
";

/// A buffer state of `VALUE_COUNT` zeros read 1 step ago (op 3), plus one by
/// `PLUS_ONE_INTO_WGSL` into a fresh buffer (op 7) made like a constant one
/// (op 5), written (op 8), read back 0 steps ago (op 10).
fn fresh_copy_executable() -> Arc<Executable> {
    const VALUES: StateId = StateId(0);
    let mut functions = ExecutableBuilder::new();
    let zeroed = {
        let mut pool = Pool::default();
        let length = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
        functions
            .add(DataFunctionCode {
                operations: vec![
                    count_of(length),
                    Operation::ZeroedBuffer(OpZeroedBuffer {
                        element: Encoding::Number(FloatWidth::F32),
                        length: BufferLength::Count(InputPin::new(output_of(0))),
                    }),
                ],
                constants: pool.constants,
                outputs: vec![DataFunctionOutput::untyped(output_of(1))],
                ..DataFunctionCode::default()
            })
            .unwrap()
    };
    let mut pool = Pool::default();
    let read = |pool: &mut Pool, steps_ago: i64| {
        Operation::StateRead(OpStateRead {
            id: VALUES,
            steps_ago: InputPin::new(constant(pool, Value::Integer(IntegerValue(steps_ago)))),
            seed_arguments: Vec::new(),
            roles: ForwardedRoles::default(),
        })
    };
    let value_count = constant(&mut pool, Value::Integer(IntegerValue(VALUE_COUNT)));
    let operations = vec![
        compute_shader(PLUS_ONE_INTO_WGSL),                        // 0
        layout(vec![storage_buffer(true), storage_buffer(false)]), // 1
        pipeline(0, 1),                                            // 2
        read(&mut pool, 1),                                        // 3
        count_of(value_count),                                     // 4
        Operation::ZeroedBuffer(OpZeroedBuffer {
            element: Encoding::Number(FloatWidth::F32),
            length: BufferLength::Count(InputPin::new(output_of(4))),
        }), // 5
        Operation::UninitializedBuffer(OpUninitializedBuffer {
            element: Encoding::Number(FloatWidth::F32),
            length: BufferLength::Like(InputPin::new(output_of(5))),
        }), // 6
        Operation::ComputePass(Box::new(OpComputePass {
            pipeline: InputPin::new(output_of(2)),
            bindings: vec![
                values_binding(0, output_of(3), BindingAccess::Read, None, false),
                values_binding(1, output_of(6), WRITTEN, None, false),
            ],
            invocation_count_x: InputPin::new(output_of(4)),
            invocation_count_y: None,
            invocation_count_z: None,
            workgroup_size: [1, 1, 1],
            workgroups_past_limit: WorkgroupsPastLimit::Refused,
        })), // 7
        Operation::StateWrite(OpStateWrite {
            id: VALUES,
            next: UntypedInputPin { from: output_of(7) },
            seed_arguments: Vec::new(),
        }), // 8
        read(&mut pool, 0),                                        // 9
        Operation::ReadBack(OpReadBack {
            data: vec![UntypedInputPin { from: output_of(9) }],
        }), // 10
    ];
    let entry = DataFunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        outputs: vec![DataFunctionOutput::untyped(output_of(10))],
        states: BTreeMap::from([(
            VALUES,
            StateDeclaration {
                data_type: DataType::NUMBER_BUFFER,
                history_depth: NonZeroUsize::MIN,
                seed: zeroed,
                seeded_together_with: Vec::new(),
            },
        )]),
        ..DataFunctionCode::default()
    };
    Arc::new(functions.finish(entry).unwrap())
}

const PLUS_ONE_INTO_WGSL: &str = r"
@group(0) @binding(0) var<storage, read> values: array<f32>;
@group(0) @binding(1) var<storage, read_write> next: array<f32>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    next[id.x] = values[id.x] + 1.0;
}
";
