//! Encodings known only at runtime: a pass rendering into the join of its
//! images' encodings, its pipeline linked again only for a new format, and
//! a conversion warning of the overshoot it clamps when only the image says
//! it overshoots.

use super::*;
use crate::operations::{
    ClampedReading, ColorTargetDesc, EncodingSource, OpColorAttachment, OpConvertImage,
    OpCountFromInteger, OpJoinImageEncodings, OpRenderPass, OpRenderPipeline,
    OpUninitializedImage, TargetFormat,
};
use crate::{Counter, OperationKind};
use slots::{
    AlphaEncoding, BoundReading, ColorLosses, ColorRange, ColorSpace, ColorStorage, Encoding, FloatWidth,
    SlotType, TypeKind,
};

fn image_encoding_type() -> DataType {
    DataType::Slot(SlotType::single(TypeKind::ImageEncoding))
}

fn srgb_f16_overshoot() -> Encoding {
    Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    }
}

/// An image at the render size in the encoding `encoding` gives.
fn uninitialized_image(encoding: Operand) -> Operation {
    Operation::UninitializedImage(OpUninitializedImage {
        encoding: EncodingSource::FromPin(InputPin::new(encoding)),
        extra_usage: wgpu::TextureUsages::empty(),
        size: InputPin::new(Operand::Parameter(0)),
    })
}

/// A pass drawing a white triangle into a cleared image in the join of the
/// encodings of an image in the value `encoding`'s: its pipeline's target
/// and its attachment both take the join, known only at runtime.
fn rendering_into_a_join() -> FunctionCode {
    let mut pool = Pool::default();
    let encoding = stored(&mut pool, "encoding", image_encoding_type());
    let red = constant(&mut pool, red());
    let start = constant(&mut pool, Value::Integer(IntegerValue(0)));
    let end = constant(&mut pool, Value::Integer(IntegerValue(3)));
    let shader = |code: &str, stage| {
        Operation::ShaderModule(OpShaderModule {
            code: code.to_owned(),
            language: ShaderLanguage::Wgsl,
            stage,
            entry_point: "main".to_owned(),
        })
    };
    let operations = vec![
        shader(
            r"
@vertex
fn main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index % 2u) * 2.0 - 1.0, f32(index / 2u) * 2.0 - 1.0, 0.0, 1.0);
}",
            ShaderStage::Vertex,
        ), // 0
        shader(
            "@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }",
            ShaderStage::Fragment,
        ), // 1
        uninitialized_image(encoding), // 2
        Operation::JoinImageEncodings(OpJoinImageEncodings {
            images: vec![InputPin::new(output_of(2))],
        }), // 3
        Operation::RenderPipeline(OpRenderPipeline {
            vertex_shader: InputPin::new(output_of(0)),
            fragment_shader: InputPin::new(output_of(1)),
            primitive: wgpu::PrimitiveState::default(),
            color_targets: vec![ColorTargetDesc {
                format: TargetFormat::OfEncoding(InputPin::new(output_of(3))),
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }],
            depth_stencil: None,
            bind_group_layouts: vec![],
            vertex_buffer_layouts: vec![],
        }), // 4
        uninitialized_image(output_of(3)), // 5
        Operation::ColorAttachment(OpColorAttachment {
            image: InputPin::new(output_of(5)),
            clear_color: Some(InputPin::new(red)),
        }), // 6
        Operation::CountFromInteger(OpCountFromInteger {
            integer: InputPin::new(end),
            fed_pin: "count".to_owned(),
        }), // 7
        Operation::RenderPass(Box::new(OpRenderPass {
            pipeline: InputPin::new(output_of(4)),
            bindings: vec![],
            depth_stencil_attachment: None,
            color_attachments: vec![InputPin::new(output_of(6))],
            vertex_buffers: vec![],
            index_buffer: None,
            vertex_start: Some(InputPin::new(start)),
            vertex_end: Some(InputPin::new(output_of(7))),
            instance_start: None,
            instance_end: None,
        })), // 8
    ];
    FunctionCode {
        operations,
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![FunctionOutput::untyped(output_of(8))],
        states: BTreeMap::new(),
    }
}

/// A pipeline whose target's format is known only at runtime is keyed by
/// the images it is resolved from, so it runs again with them, but links a
/// pipeline only for a format it has not linked yet.
#[test]
fn a_pipeline_whose_target_is_resolved_at_runtime_is_linked_again_only_for_a_new_format() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(module_of(rendering_into_a_join()))
        .unwrap();
    let (first, output) = counted(&mut runtime, |runtime| {
        step_and_render(runtime, &mut simulation)
    });
    assert_eq!(first.get(Counter::PipelinesLinked), 1);
    assert_eq!(*output.encoding(), Encoding::SRGB_U8_STRAIGHT);

    let (resized, _) = counted(&mut runtime, |runtime| {
        render_at(runtime, &simulation, ImageSize::new(8, 8).unwrap())
    });
    let pipelines_run = resized
        .by_op_kind(Counter::OpsExecuted)
        .into_iter()
        .any(|(kind, _)| kind == OperationKind::RenderPipeline);
    assert!(pipelines_run, "other images: the pipeline runs again");
    assert_eq!(resized.get(Counter::PipelinesLinked), 0);

    let mut linked_with = |encoding: Encoding| {
        set(
            &mut simulation,
            "encoding",
            Value::ImageEncoding(ImageEncodingValue(encoding)),
        );
        let (counted, output) = counted(&mut runtime, |runtime| {
            step_and_render(runtime, &mut simulation)
        });
        assert_eq!(*output.encoding(), encoding);
        counted.get(Counter::PipelinesLinked)
    };
    assert_eq!(
        linked_with(Encoding::SRGB_U8_PREMULTIPLIED),
        0,
        "the same format"
    );
    assert_eq!(linked_with(srgb_f16_overshoot()), 1);
    assert_eq!(
        linked_with(Encoding::SRGB_U8_STRAIGHT),
        0,
        "a format it linked before"
    );
}

/// The UiNode placing the reader `clamping_conversion` warns of.
fn reader() -> NodeId {
    NodeId::new(0, 1)
}

/// An image in the value `encoding`'s encoding, converted to 8 bits for a
/// reader in [0, 1] by its storage alone.
fn clamping_conversion() -> FunctionCode {
    let mut pool = Pool::default();
    let encoding = stored(&mut pool, "encoding", image_encoding_type());
    let target = constant(
        &mut pool,
        Value::ImageEncoding(ImageEncodingValue(Encoding::SRGB_U8_STRAIGHT)),
    );
    FunctionCode {
        operations: vec![
            uninitialized_image(encoding),
            Operation::ConvertImage(OpConvertImage {
                image: InputPin::new(output_of(0)),
                target: InputPin::new(target),
                also_accepted: Vec::new(),
                losses: ColorLosses::default(),
                reading: BoundReading::default(),
                fitted: None,
                warns_of_clamp: Some(ClampedReading {
                    reader: Some("Blur".to_owned()),
                    input: "image".to_owned(),
                    producer: None,
                    placed_by: Some(reader()),
                }),
            }),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![FunctionOutput::untyped(output_of(1))],
        states: BTreeMap::new(),
    }
}

/// A conversion known only at runtime to clamp an overshoot into a reader
/// in [0, 1] by its storage alone warns, at its reader; an image in range
/// is not clamped, and is not warned of.
#[test]
fn a_clamp_known_only_at_runtime_warns_at_runtime() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(module_of(clamping_conversion()))
        .unwrap();
    let mut warnings_with = |encoding: Encoding| {
        set(
            &mut simulation,
            "encoding",
            Value::ImageEncoding(ImageEncodingValue(encoding)),
        );
        step(&mut runtime, &mut simulation);
        simulation.warnings()
    };
    let warnings = warnings_with(srgb_f16_overshoot());
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].find::<NodeId>(), Some(&reader()));
    let in_range = Encoding::color(
        ColorSpace::Srgb,
        AlphaEncoding::Straight,
        ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
    )
    .unwrap();
    assert!(warnings_with(in_range).is_empty());
}
