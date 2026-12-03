//! Encodings known only at runtime: a pass rendering into the join of its
//! images' encodings, its pipeline linked again only for a new encoding, and
//! a conversion warning of the overshoot it clamps when only the image says
//! it overshoots.

use super::*;
use crate::Counter;
use crate::operations::{
    ClampedReading, ColorTargetDesc, EncodingSource, OpColorAttachment, OpConvertImage,
    OpCountFromInteger, OpJoinImageEncodings, OpMipmapped, OpRenderPass, OpRenderPipeline,
    OpUninitializedImage, TargetFormat,
};
use slots::{
    AlphaEncoding, ColorLosses, ColorRange, ColorSpace, ColorStorage, Encoding, FloatWidth,
    ResolvedReading, SlotType, ValueType,
};

fn image_encoding_type() -> DataType {
    DataType::Slot(SlotType::single(ValueType::ImageEncoding))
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

/// A pass drawing a white triangle into an image cleared to red, in the join
/// of one image's encoding, which the stored value `encoding` gives: its
/// pipeline's target and its attachment both take the join, known only at
/// runtime.
pub(super) fn rendering_into_a_join() -> DataFunctionCode {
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
                format: TargetFormat::FromPin(InputPin::new(output_of(3))),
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
    let output_types = [
        DataType::SHADER,
        DataType::SHADER,
        DataType::COLOR_IMAGE,
        image_encoding_type(),
        DataType::RENDER_PIPELINE,
        DataType::COLOR_IMAGE,
        DataType::COLOR_ATTACHMENT,
        DataType::COUNT,
        DataType::COLOR_IMAGE,
    ];
    DataFunctionCode {
        operations,
        output_types: output_types
            .into_iter()
            .map(|data_type| vec![data_type])
            .collect(),
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(8))],
        states: BTreeMap::new(),
    }
}

/// A pipeline whose target's format is known only at runtime is linked
/// again only when the encoding its pin gives changes: not when the images
/// that encoding is joined from change in size, which keeps the join's key
/// (`KeyKind::Output`), and so the pipeline's.
#[test]
fn a_pipeline_whose_target_is_resolved_at_runtime_is_linked_again_only_when_its_encoding_changes() {
    let mut runtime = Runtime::new_headless().unwrap();
    let mut simulation = runtime
        .instantiate(executable_of(rendering_into_a_join()))
        .unwrap();
    let mut step_at = |runtime: &mut Runtime, width: u32| {
        runtime
            .step::<Await>(
                &mut simulation,
                &roles_at(ImageSize::new(width, width).unwrap()),
                None,
            )
            .unwrap()
            .into_done()
            .unwrap();
    };
    let (first, _) = counted(&mut runtime, |runtime| step_at(runtime, 4));
    assert_eq!(first.get(Counter::PipelinesLinked), 1);
    let (resized, _) = counted(&mut runtime, |runtime| step_at(runtime, 8));
    assert_eq!(resized.get(Counter::PipelinesLinked), 0);

    set(
        &mut simulation,
        "encoding",
        Value::ImageEncoding(ImageEncodingValue(srgb_f16_overshoot())),
    );
    let (changed, output) = counted(&mut runtime, |runtime| {
        step_and_render(runtime, &mut simulation)
    });
    assert_eq!(*output.encoding(), srgb_f16_overshoot());
    assert_eq!(changed.get(Counter::PipelinesLinked), 1);
}

/// The UiNode placing the reader `clamping_conversion` warns of.
fn reader() -> NodeId {
    NodeId::new(0, 1)
}

/// Who `clamping_conversion` warns.
fn clamped_reading() -> ClampedReading {
    ClampedReading {
        reader: Some("Blur".to_owned()),
        input: "image".to_owned(),
        producer: None,
        placed_by: Some(reader()),
    }
}

/// An image in the value `encoding`'s encoding, converted to 8 bits for a
/// reader in [0, 1] by its storage alone, by the op `converting` makes of
/// the image and the target encoding.
fn clamping_conversion(converting: fn(Operand, Operand) -> Operation) -> DataFunctionCode {
    let mut pool = Pool::default();
    let encoding = stored(&mut pool, "encoding", image_encoding_type());
    let target = constant(
        &mut pool,
        Value::ImageEncoding(ImageEncodingValue(Encoding::SRGB_U8_STRAIGHT)),
    );
    DataFunctionCode {
        output_types: Vec::new(),
        operations: vec![
            uninitialized_image(encoding),
            converting(output_of(0), target),
        ],
        constants: pool.constants,
        stored_reads: pool.stored_reads,
        parameters: BTreeMap::from([(0, render_size_parameter())]),
        outputs: vec![DataFunctionOutput::untyped(output_of(1))],
        states: BTreeMap::new(),
    }
}

/// A conversion, or a mip chain built in another encoding, known only at
/// runtime to clamp an overshoot into a reader in [0, 1] by its storage
/// alone warns, at its reader; an image in range is not clamped, and is not
/// warned of.
#[test]
fn a_clamp_known_only_at_runtime_warns_at_runtime() {
    let converting = |image, target| {
        Operation::ConvertImage(OpConvertImage {
            image: InputPin::new(image),
            target: InputPin::new(target),
            also_accepted: Vec::new(),
            losses: ColorLosses::default(),
            reading: ResolvedReading::default(),
            fitted: None,
            runtime_clamp_warning: Some(clamped_reading()),
        })
    };
    let mipmapping = |image, target| {
        Operation::Mipmapped(OpMipmapped {
            image: InputPin::new(image),
            target: InputPin::new(target),
            also_accepted: Vec::new(),
            losses: ColorLosses::default(),
            runtime_clamp_warning: Some(clamped_reading()),
        })
    };
    for operation in [converting as fn(_, _) -> _, mipmapping] {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(executable_of(clamping_conversion(operation)))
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
}
