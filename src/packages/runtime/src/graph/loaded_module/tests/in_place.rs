//! Who a render pass writes into: the attachment's own texture when nothing
//! else holds it, another one otherwise
//! (`225-Ownership and In-Place Writes.md`). The images a chain starts from get textures seeded into the
//! store's free list, so a test can tell them apart without holding them.

use super::*;
use crate::image_data::upload_spec;
use crate::operations::{
    OpColorAttachment, OpCountFromInteger, OpDepthStencilAttachment, OpRenderPass,
    OpUninitializedDepth, OpUninitializedImage, uninitialized_depth_spec, uninitialized_image_spec,
};
use crate::operations::{OpRenderPipeline, ShaderStage};
use crate::{Counter, CounterSnapshot};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[test]
fn two_passes_chained_through_one_attachment_write_one_texture() {
    let (pool, pins) = chain_sources();
    let mut operations = pipeline_ops(None, &pins);
    operations.extend([
        uninitialized_image(pins.render_size),                   // 5
        color_attachment(output_of(5), Some(pins.red)),          // 6
        render_pass(vec![output_of(6)], None, pins.bottom_left), // 7
        color_attachment(output_of(7), None),                    // 8
        render_pass(vec![output_of(8)], None, pins.bottom_left), // 9
    ]);
    let textures = textures_after_one_frame(function_of(operations, pool, 9), &[color_spec()]);
    assert_eq!(textures.output, textures.seeded[0]);
    assert_eq!(textures.created_bytes, 0);
    assert_eq!(textures.counted.get(Counter::TextureCopies), 0);
    assert!(textures.counted.get(Counter::InPlaceWrites) > 0);
}

/// The first pass has two readers, one per output: each output is handed
/// over to its own, so the second pass writes both in place.
#[test]
fn a_pass_chained_on_both_its_color_and_its_depth_writes_both_in_place() {
    let (mut pool, pins) = chain_sources();
    let far = constant(&mut pool, Value::Number(NumberValue(1.0)));
    let mut operations = pipeline_ops(Some(DEPTH_FORMAT), &pins);
    operations.extend([
        uninitialized_image(pins.render_size),          // 5
        color_attachment(output_of(5), Some(pins.red)), // 6
        uninitialized_depth(pins.render_size),          // 7
        depth_attachment(output_of(7), Some(far)),      // 8
        render_pass(vec![output_of(6)], Some(output_of(8)), pins.bottom_left), // 9
        color_attachment(output_of(9), None),           // 10
        depth_attachment(
            Operand::Op {
                op: OpIndex(9),
                output: 1,
            },
            None,
        ), // 11
        render_pass(vec![output_of(10)], Some(output_of(11)), pins.bottom_left), // 12
    ]);
    let textures = textures_after_one_frame(
        function_of(operations, pool, 12),
        &[color_spec(), depth_spec()],
    );
    assert_eq!(textures.output, textures.seeded[0]);
    assert_eq!(textures.created_bytes, 0);
}

/// The first pass's output is also kept by a state: the second pass writes a
/// copy, and the state still holds what the first wrote.
#[test]
fn a_second_reader_of_the_first_pass_makes_the_second_write_another_texture() {
    let (pool, pins) = chain_sources();
    let mut operations = pipeline_ops(None, &pins);
    operations.extend([
        uninitialized_image(pins.render_size),                   // 5
        color_attachment(output_of(5), Some(pins.red)),          // 6
        render_pass(vec![output_of(6)], None, pins.bottom_left), // 7
        color_attachment(output_of(7), None),                    // 8
        render_pass(vec![output_of(8)], None, pins.bottom_left), // 9
        state_write(output_of(7)),                               // 10
    ]);
    let textures = textures_after_one_frame(function_of(operations, pool, 9), &[color_spec()]);
    assert_ne!(textures.output, textures.seeded[0]);
    assert_eq!(textures.state.as_ref(), Some(&textures.seeded[0]));
}

/// A cleared attachment a state also holds: the pass writes a fresh texture,
/// leaving the state's.
#[test]
fn a_cleared_attachment_something_else_holds_is_replaced() {
    let (pool, pins) = chain_sources();
    let mut operations = pipeline_ops(None, &pins);
    operations.extend([
        uninitialized_image(pins.render_size),                   // 5
        state_write(output_of(5)),                               // 6
        color_attachment(output_of(5), Some(pins.red)),          // 7
        render_pass(vec![output_of(7)], None, pins.bottom_left), // 8
    ]);
    let textures = textures_after_one_frame(function_of(operations, pool, 8), &[color_spec()]);
    assert_ne!(textures.output, textures.seeded[0]);
    assert_eq!(textures.state.as_ref(), Some(&textures.seeded[0]));
}

/// A cleared attachment that is a CPU image: the pass writes a fresh
/// texture, without uploading the pixels it clears.
#[test]
fn a_cleared_cpu_image_is_replaced_without_an_upload() {
    let (pool, pins) = chain_sources();
    let mut operations = pipeline_ops(None, &pins);
    operations.extend([
        flat_color(pins.red, pins.render_size),                  // 5
        color_attachment(output_of(5), Some(pins.red)),          // 6
        render_pass(vec![output_of(6)], None, pins.bottom_left), // 7
    ]);
    let textures =
        textures_after_one_frame(function_of(operations, pool, 7), &[cpu_image_target_spec()]);
    assert_eq!(textures.output, textures.seeded[0]);
    assert_eq!(textures.created_bytes, 0);
}

/// A loaded attachment that is a CPU image nothing uploaded: its pixels go
/// straight into the texture the pass writes, with no upload beside it.
#[test]
fn a_loaded_cpu_image_is_uploaded_straight_into_the_texture_written() {
    let (pool, pins) = chain_sources();
    let mut operations = pipeline_ops(None, &pins);
    operations.extend([
        flat_color(pins.red, pins.render_size),                  // 5
        color_attachment(output_of(5), None),                    // 6
        render_pass(vec![output_of(6)], None, pins.bottom_left), // 7
    ]);
    let textures =
        textures_after_one_frame(function_of(operations, pool, 7), &[cpu_image_target_spec()]);
    assert_eq!(textures.output, textures.seeded[0]);
    assert_eq!(textures.created_bytes, 0);
    // The white triangle covers the bottom-left half, the loaded red the rest.
    assert_eq!(
        textures.output_pixels.get_pixel(0, 3).0,
        [255, 255, 255, 255]
    );
    assert_eq!(textures.output_pixels.get_pixel(3, 0).0, [255, 0, 0, 255]);
}

/// Two passes loading one attachment: the first, an earlier reader, writes a
/// copy and lets go of the attachment, so the second, its last reader, writes
/// it in place - after the first read it. The first draws over the red the
/// half already white, the second the other half.
#[test]
fn an_earlier_reader_that_lets_go_leaves_the_last_one_writing_in_place() {
    let (pool, pins) = chain_sources();
    let mut operations = pipeline_ops(None, &pins);
    operations.extend([
        uninitialized_image(pins.render_size),                   // 5
        color_attachment(output_of(5), Some(pins.red)),          // 6
        render_pass(vec![output_of(6)], None, pins.bottom_left), // 7
        color_attachment(output_of(7), None),                    // 8
        render_pass(vec![output_of(8)], None, pins.bottom_left), // 9
        render_pass(vec![output_of(8)], None, pins.top_right),   // 10
        state_write(output_of(9)),                               // 11
    ]);
    let textures = textures_after_one_frame(function_of(operations, pool, 10), &[color_spec()]);
    assert_eq!(textures.output, textures.seeded[0]);
    assert_ne!(textures.state.as_ref(), Some(&textures.seeded[0]));
    let state_pixels = textures.state_pixels.unwrap();
    assert_eq!(state_pixels.get_pixel(0, 3).0, [255, 255, 255, 255]);
    assert_eq!(state_pixels.get_pixel(3, 0).0, [255, 0, 0, 255]);
    assert_eq!(
        textures.output_pixels.get_pixel(0, 3).0,
        [255, 255, 255, 255]
    );
    assert_eq!(
        textures.output_pixels.get_pixel(3, 0).0,
        [255, 255, 255, 255]
    );
}

/// The attachment's last reader feeds a state, which only a step pulls: in a
/// render, the pass before it is the last reader that runs, and writes the
/// attachment in place.
#[test]
fn the_last_reader_that_runs_writes_in_place() {
    let (pool, pins) = chain_sources();
    let mut operations = pipeline_ops(None, &pins);
    operations.extend([
        uninitialized_image(pins.render_size),                   // 5
        color_attachment(output_of(5), Some(pins.red)),          // 6
        render_pass(vec![output_of(6)], None, pins.bottom_left), // 7
        render_pass(vec![output_of(6)], None, pins.top_right),   // 8
        state_write(output_of(8)),                               // 9
    ]);
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(module_with_image_state(
            function_of(operations, pool, 7),
            STATE,
        ))
        .unwrap();
    step(&mut runtime, &mut simulation);
    // At another size than the step's: the render runs its passes again.
    let (counted, _) = counted(&mut runtime, |runtime| {
        render_at(runtime, &simulation, ImageSize::new(8, 8).unwrap())
    });
    assert!(counted.get(Counter::InPlaceWrites) > 0);
    assert_eq!(counted.get(Counter::TextureCopies), 0);
}

/// A state keeps the first pass's output before the second pass loads it: the
/// second writes a copy, although it is the output's last reader.
#[test]
fn an_earlier_reader_that_keeps_a_reference_makes_the_last_one_write_a_copy() {
    let (pool, pins) = chain_sources();
    let mut operations = pipeline_ops(None, &pins);
    operations.extend([
        uninitialized_image(pins.render_size),                   // 5
        color_attachment(output_of(5), Some(pins.red)),          // 6
        render_pass(vec![output_of(6)], None, pins.bottom_left), // 7
        state_write(output_of(7)),                               // 8
        color_attachment(output_of(7), None),                    // 9
        render_pass(vec![output_of(9)], None, pins.bottom_left), // 10
    ]);
    let textures = textures_after_one_frame(function_of(operations, pool, 10), &[color_spec()]);
    assert_ne!(textures.output, textures.seeded[0]);
    assert_eq!(textures.state.as_ref(), Some(&textures.seeded[0]));
    // Exactly the copy the state's reference makes necessary, and the op
    // that made it named.
    assert_eq!(textures.counted.get(Counter::TextureCopies), 1);
    assert!(
        !textures
            .counted
            .by_op_kind(Counter::TextureCopies)
            .is_empty()
    );
}

struct ChainPins {
    render_size: Operand,
    red: Operand,
    /// The triangle of the quad covering its bottom-left half.
    bottom_left: Vertices,
    /// The triangle of the quad covering its top-right half.
    top_right: Vertices,
    /// The ends of `bottom_left` and `top_right`, integers which ops 3 and 4
    /// count.
    vertex_ends: [Operand; 2],
}

/// The range of `pipeline_ops`' vertices a pass draws.
#[derive(Clone, Copy)]
struct Vertices {
    start: Operand,
    end: Operand,
}

fn chain_sources() -> (Pool, ChainPins) {
    let mut pool = Pool::default();
    let red = constant(&mut pool, red());
    let mut integer = |integer| constant(&mut pool, Value::Integer(IntegerValue(integer)));
    let pins = ChainPins {
        render_size: Operand::Parameter(0),
        red,
        bottom_left: Vertices {
            start: integer(0),
            end: output_of(3),
        },
        top_right: Vertices {
            start: integer(1),
            end: output_of(4),
        },
        vertex_ends: [integer(3), integer(4)],
    };
    (pool, pins)
}

fn function_of(operations: Vec<Operation>, pool: Pool, output_op: usize) -> Function {
    Function {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![FunctionOutput::untyped(output_of(output_op))],
        states: BTreeMap::new(),
    }
}

/// Ops 0 to 2: a pipeline drawing in white the full-screen quad's triangles
/// a pass's `Vertices` pick, and with a `depth_format`, writing a depth that
/// always passes its test; ops 3 and 4: the counts its `Vertices` end at.
fn pipeline_ops(depth_format: Option<wgpu::TextureFormat>, pins: &ChainPins) -> Vec<Operation> {
    let count_of = |integer: Operand| {
        Operation::CountFromInteger(OpCountFromInteger {
            label: None,
            integer: InputPin::new(integer),
            fed_pin: "count".to_owned(),
        })
    };
    let shader = |code: &str, stage| {
        Operation::ShaderModule(OpShaderModule {
            label: None,
            code: code.to_owned(),
            language: ShaderLanguage::Wgsl,
            stage,
            entry_point: "main".to_owned(),
        })
    };
    vec![
        shader(
            r"
@vertex
fn main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index % 2u) * 2.0 - 1.0, f32(index / 2u) * 2.0 - 1.0, 0.0, 1.0);
}",
            ShaderStage::Vertex,
        ),
        shader(
            "@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }",
            ShaderStage::Fragment,
        ),
        Operation::RenderPipeline(OpRenderPipeline {
            label: None,
            vertex_shader: InputPin::new(output_of(0)),
            fragment_shader: InputPin::new(output_of(1)),
            primitive: wgpu::PrimitiveState::default(),
            color_targets: vec![wgpu::ColorTargetState {
                format: FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }],
            depth_stencil: depth_format.map(|format| wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            bind_group_layouts: vec![],
            vertex_buffer_layouts: vec![],
        }),
        count_of(pins.vertex_ends[0]),
        count_of(pins.vertex_ends[1]),
    ]
}

fn uninitialized_image(size: Operand) -> Operation {
    Operation::UninitializedImage(OpUninitializedImage {
        label: None,
        encoding: Encoding::SRGB_U8_STRAIGHT,
        extra_usage: wgpu::TextureUsages::empty(),
        size: InputPin::new(size),
    })
}

/// The texture a pass writing a CPU image acquires: its upload's, which a
/// pass can render into.
fn cpu_image_target_spec() -> TextureSpec {
    let upload = upload_spec(size(), FORMAT);
    TextureSpec {
        usage: upload.usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
        ..upload
    }
}

/// The texture `uninitialized_image` acquires at the test's render size.
fn color_spec() -> TextureSpec {
    uninitialized_image_spec(
        size(),
        FORMAT,
        wgpu::TextureUsages::empty(),
        wgpu::Features::empty(),
    )
}

fn uninitialized_depth(size: Operand) -> Operation {
    Operation::UninitializedDepth(OpUninitializedDepth {
        label: None,
        format: DEPTH_FORMAT,
        size: InputPin::new(size),
    })
}

/// The texture `uninitialized_depth` acquires at the test's render size.
fn depth_spec() -> TextureSpec {
    uninitialized_depth_spec(size(), DEPTH_FORMAT)
}

/// `clear_color` absent: the pass loads the image.
fn color_attachment(image: Operand, clear_color: Option<Operand>) -> Operation {
    Operation::ColorAttachment(OpColorAttachment {
        label: None,
        image: InputPin::new(image),
        clear_color: clear_color.map(InputPin::new),
    })
}

/// `clear_depth` absent: the pass loads the depth.
fn depth_attachment(depth: Operand, clear_depth: Option<Operand>) -> Operation {
    Operation::DepthStencilAttachment(OpDepthStencilAttachment {
        label: None,
        depth: InputPin::new(depth),
        clear_depth: clear_depth.map(InputPin::new),
    })
}

/// A pass of `pipeline_ops`' pipeline.
fn render_pass(
    color_attachments: Vec<Operand>,
    depth_stencil_attachment: Option<Operand>,
    vertices: Vertices,
) -> Operation {
    Operation::RenderPass(Box::new(OpRenderPass {
        label: None,
        pipeline: InputPin::new(output_of(2)),
        bindings: vec![],
        depth_stencil_attachment: depth_stencil_attachment.map(InputPin::new),
        color_attachments: color_attachments.into_iter().map(InputPin::new).collect(),
        vertex_buffers: vec![],
        index_buffer: None,
        vertex_start: Some(InputPin::new(vertices.start)),
        vertex_end: Some(InputPin::new(vertices.end)),
        instance_start: None,
        instance_end: None,
    }))
}

const STATE: StateId = StateId(7);

fn state_write(image: Operand) -> Operation {
    Operation::StateWrite(OpStateWrite {
        seed_arguments: Vec::new(),
        label: None,
        id: STATE,
        next: UntypedInputPin { from: image },
    })
}

/// The textures a frame of a chain ends with, compared by identity, and the
/// pixels of its output and its state. Identity alone cannot tell a texture
/// written in place from one a copy went into: within a frame, the store
/// lends a released texture again, so a copy can land in the very texture its
/// source was taken out of.
struct ChainTextures {
    /// The textures the chain's images are given, one per seeded spec.
    seeded: Vec<wgpu::Texture>,
    output: wgpu::Texture,
    output_pixels: image::RgbaImage,
    /// The texture of `STATE`'s newest image, when the chain writes one.
    state: Option<wgpu::Texture>,
    state_pixels: Option<image::RgbaImage>,
    /// The bytes of the textures the frame created: none when every write
    /// went in place.
    created_bytes: u64,
    /// What the frame counted.
    counted: CounterSnapshot,
}

/// One frame of `function`, whose images of the `seeds` specs are given
/// textures the test knows: ones released to the store's free list just
/// before, which its next acquire of each spec returns.
fn textures_after_one_frame(function: Function, seeds: &[TextureSpec]) -> ChainTextures {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(module_with_image_state(function, STATE))
        .unwrap();
    let seeded = {
        let pooled: Vec<PooledTexture> = seeds
            .iter()
            .map(|spec| runtime.acquire_texture(spec).unwrap())
            .collect();
        pooled.iter().map(|pooled| (**pooled).clone()).collect()
    };
    let bytes_before = runtime.memory_caps_and_use().1.vram;
    let (counted, output) = counted(&mut runtime, |runtime| {
        step_and_render(runtime, &mut simulation)
    });
    let state = simulation
        .state
        .states
        .history(&CallPath::entry(), STATE)
        .and_then(StateHistory::newest)
        .map(|entry| match &entry.value.data {
            Data::Image(image) => image.clone(),
            other => panic!("the state holds an image, not {other:?}"),
        });
    let created_bytes = runtime
        .memory_caps_and_use()
        .1
        .vram
        .saturating_sub(bytes_before);
    let mut pixels_of = |image: &ImageData| runtime.to_cpu_image_rgba8(image).unwrap();
    let output_pixels = pixels_of(&output);
    let state_pixels = state.as_ref().map(&mut pixels_of);
    let mut texture_of = |image: &ImageData| (*runtime.to_gpu_texture(image).unwrap()).clone();
    ChainTextures {
        output: texture_of(&output),
        output_pixels,
        state: state.as_ref().map(&mut texture_of),
        state_pixels,
        seeded,
        created_bytes,
        counted,
    }
}
