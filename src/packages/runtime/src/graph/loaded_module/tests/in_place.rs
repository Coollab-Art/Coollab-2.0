//! Who a render pass writes into: the attachment's own texture when nothing
//! else holds it, another one otherwise (`225-Ownership and In-Place
//! Writes.md`). The image the chain starts from is a texture seeded into the
//! store's free list, so a test can tell it apart without holding it.

use super::*;
use crate::operations::{OpColorAttachment, OpRenderPass, OpUninitializedImage};
use crate::operations::{OpRenderPipeline, ShaderStage};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[test]
fn two_passes_chained_through_one_attachment_write_one_texture() {
    let (mut sources, pins) = chain_sources();
    let mut operations = pipeline_ops();
    operations.extend([
        uninitialized_image(pins.render_size),
        color_attachment(output_of(3), Some(pins.red)),
        render_pass(vec![output_of(4)], pins.vertex_end),
        color_attachment(output_of(5), None),
        render_pass(vec![output_of(6)], pins.vertex_end),
    ]);
    let textures = chain_textures(function_of(operations, &mut sources, 7));
    assert_eq!(textures.output, textures.seeded);
    assert_eq!(textures.created_bytes, 0);
}

/// The first pass's output is also kept by a ring: the second pass writes a
/// copy, and the ring still holds what the first wrote.
#[test]
fn a_second_reader_of_the_first_pass_makes_the_second_write_another_texture() {
    let (mut sources, pins) = chain_sources();
    let mut operations = pipeline_ops();
    operations.extend([
        uninitialized_image(pins.render_size),
        color_attachment(output_of(3), Some(pins.red)),
        render_pass(vec![output_of(4)], pins.vertex_end),
        color_attachment(output_of(5), None),
        render_pass(vec![output_of(6)], pins.vertex_end),
        ring_write(output_of(5)),
    ]);
    let textures = chain_textures(function_of(operations, &mut sources, 7));
    assert_ne!(textures.output, textures.seeded);
    assert_eq!(textures.ring.as_ref(), Some(&textures.seeded));
}

/// A cleared attachment a ring also holds: the pass writes a fresh texture,
/// leaving the ring's.
#[test]
fn a_cleared_attachment_something_else_holds_is_replaced() {
    let (mut sources, pins) = chain_sources();
    let mut operations = pipeline_ops();
    operations.extend([
        uninitialized_image(pins.render_size),
        ring_write(output_of(3)),
        color_attachment(output_of(3), Some(pins.red)),
        render_pass(vec![output_of(5)], pins.vertex_end),
    ]);
    let textures = chain_textures(function_of(operations, &mut sources, 6));
    assert_ne!(textures.output, textures.seeded);
    assert_eq!(textures.ring.as_ref(), Some(&textures.seeded));
}

/// Two pins of one op reading an output are two readers of it.
#[test]
fn an_output_read_by_two_pins_of_one_op_is_not_handed_over() {
    let (mut sources, pins) = chain_sources();
    let mut operations = pipeline_ops();
    operations.extend([
        uninitialized_image(pins.render_size),
        color_attachment(output_of(3), Some(pins.red)),
        render_pass(vec![output_of(4), output_of(4)], pins.vertex_end),
    ]);
    let runtime = Runtime::new_headless().unwrap();
    let loaded = loaded_module_of(&runtime, function_of(operations, &mut sources, 5)).unwrap();
    assert_eq!(&loaded.entry_plan().hands_over[3..], [true, false, false]);
}

struct ChainPins {
    render_size: OutputPinRef,
    red: OutputPinRef,
    vertex_end: OutputPinRef,
}

fn chain_sources() -> (Vec<Source>, ChainPins) {
    let mut sources = vec![Source::RenderSize];
    let red = constant(&mut sources, red());
    let vertex_end = constant(&mut sources, Value::Int(IntValue(3)));
    let pins = ChainPins {
        render_size: OutputPinRef::Source(SourceIndex(0)),
        red,
        vertex_end,
    };
    (sources, pins)
}

fn function_of(operations: Vec<Operation>, sources: &mut Vec<Source>, output: usize) -> Function {
    Function {
        operations,
        sources: std::mem::take(sources),
        output: Some(output_of(output)),
        variables: vec![],
    }
}

/// Ops 0 to 2: a pipeline drawing one triangle in one color.
fn pipeline_ops() -> Vec<Operation> {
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
            depth_stencil: None,
            bind_group_layouts: vec![],
            vertex_buffer_layouts: vec![],
        }),
    ]
}

fn uninitialized_image(size: OutputPinRef) -> Operation {
    Operation::UninitializedImage(OpUninitializedImage {
        label: None,
        format: FORMAT,
        size: InputPin::new(size),
    })
}

/// The spec `uninitialized_image` acquires at the test's render size.
fn uninitialized_image_spec() -> TextureSpec {
    TextureSpec {
        size: size(),
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        mip_level_count: max_mip_levels(size()),
    }
}

/// `clear_color` absent: the pass loads the image.
fn color_attachment(image: OutputPinRef, clear_color: Option<OutputPinRef>) -> Operation {
    Operation::ColorAttachment(OpColorAttachment {
        label: None,
        image: InputPin::new(image),
        clear_color: clear_color.map(InputPin::new),
    })
}

/// A pass of `pipeline_ops`' pipeline.
fn render_pass(color_attachments: Vec<OutputPinRef>, vertex_end: OutputPinRef) -> Operation {
    Operation::RenderPass(Box::new(OpRenderPass {
        label: None,
        pipeline: InputPin::new(output_of(2)),
        bind_groups: vec![],
        depth_stencil_attachment: None,
        color_attachments: color_attachments.into_iter().map(InputPin::new).collect(),
        vertex_buffers: vec![],
        index_buffer: None,
        vertex_start: None,
        vertex_end: Some(InputPin::new(vertex_end)),
        instance_start: None,
        instance_end: None,
    }))
}

const RING: FrameHistoryId = FrameHistoryId(7);

fn ring_write(image: OutputPinRef) -> Operation {
    Operation::FrameHistoryWrite(OpFrameHistoryWrite {
        history_id: RING,
        max_frames_ago: 1,
        image: InputPin::new(image),
    })
}

/// The textures a frame of a chain ends with, compared by identity. Identity
/// alone cannot tell a texture written in place from one a copy went into:
/// within a frame, the store lends a released texture again, so a copy can
/// land in the very texture its source was taken out of.
struct ChainTextures {
    /// The texture the chain's uninitialized image is given.
    seeded: wgpu::Texture,
    output: wgpu::Texture,
    /// The newest image of `RING`, when the chain writes one.
    ring: Option<wgpu::Texture>,
    /// The bytes of the textures the frame created: none when every write
    /// went in place.
    created_bytes: u64,
}

/// One frame of `function`, whose uninitialized image of the render size
/// is given a texture the test knows: one released to the store's free list
/// just before, which its next acquire of that spec returns.
fn chain_textures(function: Function) -> ChainTextures {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime.instantiate(module_of(function)).unwrap();
    let seeded = {
        let pooled = runtime.acquire_texture(&uninitialized_image_spec()).unwrap();
        (*pooled).clone()
    };
    let bytes_before = runtime.memory_caps_and_use().1.vram;
    let mut blackboard = blackboard();
    runtime
        .step_by(
            &mut simulation,
            &mut blackboard,
            Duration::from_millis(16),
            Some(size()),
        )
        .unwrap();
    let output = runtime
        .render(&simulation, &blackboard, size())
        .unwrap()
        .unwrap();
    let ring = simulation
        .state
        .frame_histories
        .get(CallPath::entry(), RING)
        .and_then(|ring| ring.sample(i64::MAX))
        .map(|entry| entry.image.clone());
    let created_bytes = runtime.memory_caps_and_use().1.vram - bytes_before;
    let mut texture_of =
        |image: &ImageData| (*runtime.with_frame(|ctx| image.as_gpu_texture(ctx)).unwrap()).clone();
    ChainTextures {
        output: texture_of(&output),
        ring: ring.as_ref().map(&mut texture_of),
        seeded,
        created_bytes,
    }
}
