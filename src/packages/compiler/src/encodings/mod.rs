//! The pass making every input's declaration a contract the compiler
//! satisfies: where what arrives at an input is not what it declares, it
//! inserts an explicit conversion IrNode before it, one per producer and
//! target, shared by every input needing it. A single value of a subtype of
//! the input's type (an integer into a number), or a number into a length, which `connect` accepts, is
//! converted to it (`convert_implicit_values`). An image arriving in an encoding
//! the input does not accept - a colour in another transfer, a direction mapped
//! into 8 bits where floats are read - is converted to the input's best
//! accepted one; one a pass reads above level 0 gets a mip chain built in
//! that encoding instead, which converts it too (`place_mip_chains`); a
//! value arriving at a uniform field of another ValueType than the field stores (a
//! date in a `vec4`, an enum in an `int`) to that ValueType. A buffer in an
//! encoding the input does not accept is refused: no IrNode converts one.
//! It runs once per
//! unit, after expansion and before codegen, in `compile_unit`, the only way
//! to codegen. A `Color` past 1 read by an input holding only [0, 1] is
//! clamped by its conversion; `clamp_warning` warns when the clamp loses
//! what the input could otherwise have used, and where only the image's
//! data tells whether it overshoots, its conversion warns at runtime
//! (`OpConvertImage::runtime_clamp_warning`). `Radiance` read as a `Color`
//! is tonemapped instead (`271-Color and Radiance.md`). A unit's output its
//! caller reads as another type (`GraphOutput::accepts`: a body's
//! `Radiance` its container reads as a `Color`) is converted as before such
//! an input. See `254-Encodings as Contracts.md`.
//!
//! A Bundle input's parts accept encodings each: the pass first rebuilds one
//! a part of which needs a conversion member by member
//! (`rebundle_per_member`), each part then converted like a leaf input.

mod conversions;
mod produced;
mod rebundle;

pub(crate) use conversions::{
    ImageConversion, OvershootLoss, clamp_warning, clamped_reading, image_conversion,
    produced_image,
};
pub(crate) use produced::ProducedEncodings;

use crate::convert::convert_implicitly;
use crate::hir_graph::HirNode;
use crate::ir::{HirCountFromInteger, IrGraph, IrNode, output_spec, place_mip_chains};
use crate::pin::{
    InputPinGroup, IntoOutputPin, OutputPin, OutputPinAddress, PinType, TypedAtConstruction,
    is_implicit_value_conversion, is_integer_into_count,
};
use crate::uniform_field::authoring_data_type_of;
use conversions::{
    PendingConversion, add_conversion, pending_conversion_of, pending_conversion_of_output,
    pending_conversion_to_leader,
};
use rebundle::rebundle_per_member;
use runtime::operations::prelude::{DataType, DtyInteger};
use slots::MemberPath;
use std::collections::HashMap;
use std::hash::Hash;
use utils::{Error, OptionExt, Result, internal_error};

/// The pass the module's `//!` describes, on `graph`: what it did that
/// degrades the result, as warnings.
pub(crate) fn insert_conversions(graph: &mut IrGraph) -> Result<Vec<Error>> {
    verify_declared_encodings(graph)?;
    let mut value_conversions = SharedConversions::default();
    convert_implicit_values(graph, &mut value_conversions)?;
    let mut warnings = place_mip_chains(graph)?;
    warnings.extend(convert_encodings(graph)?);
    convert_uniform_fields(graph, &mut value_conversions)?;
    Ok(warnings)
}

/// Every part of a ValueType with an encoding choice (`ValueType::has_encoding_choice`)
/// of every IrNode's inputs declares what it accepts, and of its outputs what
/// they produce (`AcceptedEncodings::Any`, `ProducedEncoding::AtRuntime` where that is what
/// it means): a static pin cannot be built without it, this catches a pin
/// typed at runtime. Our bug otherwise.
fn verify_declared_encodings(graph: &IrGraph) -> Result<()> {
    for node in &graph.nodes {
        // Its variant, for an IrNode no label names.
        let named = || match node.label() {
            Some(label) => format!("'{label}'"),
            None => <&'static str>::from(node).to_owned(),
        };
        let part = |path: &MemberPath| {
            if path.is_root() {
                String::new()
            } else {
                format!(", at `{path}`")
            }
        };
        for pin in node.input_pins() {
            for path in pin.pin_type().parts_with_encoding_choice() {
                if !pin.accepts().iter().any(|(declared, ..)| *declared == path) {
                    return Err(internal_error!(
                        "the input `{}` of {} declares no encoding it accepts{}",
                        pin.name(),
                        named(),
                        part(&path)
                    ));
                }
            }
        }
        // What a Bundle's parts produce is followed to what fills them
        // (`produced_encoding`).
        if matches!(node, IrNode::Bundle(_) | IrNode::BundleMember(_)) {
            continue;
        }
        for output in node.output_pin_specs() {
            for path in output.pin_type.parts_with_encoding_choice() {
                if !output
                    .produces
                    .iter()
                    .any(|(declared, ..)| *declared == path)
                {
                    return Err(internal_error!(
                        "the output `{}` of {} declares no encoding it produces{}",
                        output.name,
                        named(),
                        part(&path)
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The conversions inserted so far, by what each converts: one per
/// producer and target, shared by every input needing it.
struct SharedConversions<Key>(HashMap<Key, OutputPin<TypedAtConstruction>>);

impl<Key> Default for SharedConversions<Key> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<Key: Hash + Eq> SharedConversions<Key> {
    /// The conversion of `key`, inserted by `insert` the first time.
    fn get_or_insert(
        &mut self,
        key: Key,
        insert: impl FnOnce() -> Result<OutputPin<TypedAtConstruction>>,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        if let Some(converted) = self.0.get(&key) {
            return Ok(converted.clone());
        }
        let converted = insert()?;
        self.0.insert(key, converted.clone());
        Ok(converted)
    }
}

/// What a single value is converted to, from which producer.
type ValueConversionKey = (OutputPinAddress, DataType);

/// Feeds each input wired a single value it reads without a wire choosing how, which `connect`
/// accepts (`is_implicit_value_conversion`: an integer into a number),
/// through the `OpConvert` of that step, shared by every input
/// converting one producer's output to one type, and each count wired an
/// integer through a `HirCountFromInteger` of its own, which names the pin
/// in its user error. The runtime then receives exactly what each op and
/// call declares.
fn convert_implicit_values(
    graph: &mut IrGraph,
    conversions: &mut SharedConversions<ValueConversionKey>,
) -> Result<()> {
    let mut to_convert = Vec::new();
    for (consumer, node) in graph.nodes.iter().enumerate() {
        for (pin_index, pin) in node.input_pins().iter().enumerate() {
            let Some(from) = pin.from() else {
                continue;
            };
            // What a ValueFunction calls converts in its consumer's code, never on a wire.
            let (PinType::Data(produced), PinType::Data(expected)) =
                (output_spec(&graph.nodes, from)?.pin_type, pin.pin_type())
            else {
                continue;
            };
            if is_implicit_value_conversion(&produced, &expected)
                || is_integer_into_count(&produced, &expected)
            {
                let producer = OutputPin::new_typed(from, produced);
                to_convert.push((
                    consumer,
                    pin_index,
                    pin.name().to_owned(),
                    producer,
                    expected,
                ));
            }
        }
    }
    for (consumer, pin_index, pin_name, producer, target) in to_convert {
        let converted = if is_integer_into_count(&producer.pin_type().into_data_type()?, &target) {
            let mut count = HirCountFromInteger::new(pin_name);
            count.integer.connect(producer.try_typed::<DtyInteger>()?);
            graph.add_node(count).into_output_pin()
        } else {
            let key = (producer.address, target.clone());
            conversions.get_or_insert(key, || convert_implicitly(graph, producer, target))?
        };
        let node = graph
            .nodes
            .get_mut(consumer)
            .internal_context("an IrNode index out of the graph")?;
        let mut pins = node.input_pins_mut();
        let pin = pins
            .get_mut(pin_index)
            .internal_context("an input pin out of its IrNode")?;
        pin.connect_dyn(converted)?;
    }
    Ok(())
}

/// The encoding half of [`insert_conversions`], and its warnings.
fn convert_encodings(graph: &mut IrGraph) -> Result<Vec<Error>> {
    rebundle_per_member(graph)?;
    let mut warnings = Vec::new();
    let mut conversions = SharedConversions::<PendingConversion>::default();
    let mut known = ProducedEncodings::default();
    // Only the IrNodes present before the conversions: they accept whatever
    // arrives.
    let original_count = graph.nodes.len();
    for consumer in 0..original_count {
        let mut pending = Vec::new();
        {
            let node = graph
                .nodes
                .get(consumer)
                .internal_context("an IrNode index out of the graph")?;
            let pins = node.input_pins();
            for (pin_index, pin) in pins.iter().enumerate() {
                let shared_with = match node {
                    IrNode::Call(call) => call.shares_encoding_with(pin.name()),
                    _ => None,
                };
                let conversion = match shared_with {
                    Some(leader) => {
                        let leader = pins
                            .iter()
                            .find(|other| other.name() == leader)
                            .with_internal_context(|| {
                                format!("`{}` shares the encoding of `{leader}`, which it has no pin for", pin.name())
                            })?;
                        pending_conversion_to_leader(graph, &mut known, *pin, *leader)?
                    }
                    None => pending_conversion_of(graph, &mut known, *pin)?,
                };
                if let Some(conversion) = conversion {
                    let (conversion, warning) = conversion.read_by(graph, node, pin.name());
                    warnings.extend(warning);
                    pending.push((pin_index, conversion));
                }
            }
        }
        if !pending.is_empty() {
            // What its outputs produce follows its inputs, rewired now.
            known = ProducedEncodings::default();
        }
        for (pin_index, conversion) in pending {
            let converted = conversions
                .get_or_insert(conversion.clone(), || add_conversion(graph, &conversion))?;
            let node = graph
                .nodes
                .get_mut(consumer)
                .internal_context("an IrNode index out of the graph")?;
            let mut pins = node.input_pins_mut();
            let pin = pins
                .get_mut(pin_index)
                .internal_context("an input pin out of its IrNode")?;
            pin.connect_dyn(converted)?;
        }
    }
    // TODO(Color) warn of a clamp an output's conversion makes: its reader is
    // the unit's caller, outside this graph, so no warning names it. None
    // clamps yet, the Switcher's reading keeping overshoots.
    let mut pending = Vec::new();
    for (index, output) in graph.outputs.iter().enumerate() {
        if let Some(conversion) = pending_conversion_of_output(graph, &mut known, output)? {
            pending.push((index, conversion));
        }
    }
    for (index, conversion) in pending {
        let converted =
            conversions.get_or_insert(conversion.clone(), || add_conversion(graph, &conversion))?;
        let output = graph
            .outputs
            .get_mut(index)
            .internal_context("a graph output index out of the graph")?;
        output.from = converted.address;
    }
    Ok(warnings)
}

/// Feeds each uniform field taking another ValueType than it stores
/// (`UboField::taken_value_type`: a shader has no type for a date or an enum, so a
/// `vec4` or an `int` stores it) through a conversion to the ValueType it stores.
/// The uniform write then only narrows a value to its field's width.
// TODO(Compiler) an op-fusion pass would fold each conversion into the
// uniform write it feeds (`Op Fusion.md`).
fn convert_uniform_fields(
    graph: &mut IrGraph,
    conversions: &mut SharedConversions<ValueConversionKey>,
) -> Result<()> {
    let mut to_convert = Vec::new();
    for (buffer, node) in graph.nodes.iter().enumerate() {
        let IrNode::UniformBuffer(uniform_buffer) = node else {
            continue;
        };
        for (field, producer) in uniform_buffer.fields_to_convert() {
            // Codegen refuses the unplugged pin.
            let Some(producer) = producer else {
                continue;
            };
            let stored = uniform_buffer
                .layout
                .fields
                .get(field)
                .internal_context("a uniform field out of its buffer")?
                .stored
                .encoding();
            to_convert.push((buffer, field, producer, authoring_data_type_of(stored)));
        }
    }
    for (buffer, field, producer, target) in to_convert {
        let key = (producer.address, target.clone());
        let converted =
            conversions.get_or_insert(key, || convert_implicitly(graph, producer, target))?;
        let Some(IrNode::UniformBuffer(uniform_buffer)) = graph.nodes.get_mut(buffer) else {
            return Err(internal_error!(
                "a uniform buffer moved while its fields were converted"
            ));
        };
        uniform_buffer.feed_converted(field, converted)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Callee;
    use crate::convert_image_with;
    use crate::hir_graph::HirGraph;
    use crate::image::HirLoadImage;
    use crate::ir::UpdateRate;
    use crate::ir::{HirBundle, HirBundleMember};
    use crate::ir::{HirCall, HirConstant, HirParameterDyn, HirResizeImage, HirUninitializedImage};
    use crate::pin::IntoOutputPin;
    use crate::test_utils::codegen_blocking;
    use runtime::NodeId;
    use runtime::UiNodePath;
    use runtime::operations::prelude::Operand;
    use runtime::operations::prelude::{
        DataType, FilePixels, InterpolationFilter, Operation, ResizePlacement,
    };
    use slots::Held;
    use slots::prelude::PathValue;
    use slots::{
        AcceptedEncodings, AcceptedRange, AlphaEncoding, AlphaRemoval, BoundTypes, BundleContract,
        ClampReason, ColorAccepts, ColorParts, ColorRange, Encoding, Format, InputSlot,
        InputSlotContract, Interface, LeafType, OutputSlot, OutputSlotContract, Part,
        ProducedEncoding, RadianceToColor, ResolvedConversion, ResolvedValueConversion, SlotId,
        SlotType, StorageFormats, StorageRequirement, Stored, Transfer, ValueType, WireReading,
    };

    /// What an input reads: the encodings it accepts, and the storage it requires.
    type Reads = (AcceptedEncodings, Option<StorageRequirement>);

    /// An image arriving in an encoding its reader accepts goes straight in;
    /// another gets a conversion, and the graph still codegens.
    #[test]
    fn a_conversion_is_inserted_only_on_a_mismatch() {
        for (arriving, converts) in [
            (linear_premultiplied_f16(), false),
            (Stored::SRGB_U8_STRAIGHT, true),
        ] {
            let mut graph = IrGraph::new();
            let image = uninitialized(&mut graph, arriving);
            let mut resized = HirResizeImage::new(image).unwrap();
            resized
                .placement
                .connect(graph.add_node(HirConstant::new(ResizePlacement::Fit)));
            resized
                .filter
                .connect(graph.add_node(HirConstant::new(InterpolationFilter::Linear)));
            resized
                .target_size
                .connect(graph.test_render_size_parameter());
            let resized = graph.add_node(resized);
            graph.set_output(resized);
            let function = codegen_blocking(&graph).unwrap();
            let has_conversion = function
                .entry_function()
                .code
                .operations
                .iter()
                .any(|operation| matches!(operation, Operation::ConvertImage(_)));
            assert_eq!(has_conversion, converts);
        }
    }

    /// Each part of a Bundle input is converted as its own contract says: of
    /// two sRGB images, only the one read as linear light is converted.
    #[test]
    fn a_bundle_input_converts_each_part_as_it_accepts() {
        let linear_premultiplied = linear_premultiplied();
        let image_member = |id: &str, accepted: Encoding| {
            InputSlotContract::new(
                SlotId::new(id).unwrap(),
                LeafType::COLOR_IMAGE,
                AcceptedEncodings::List(vec![accepted]),
            )
        };
        let images = BundleContract::new(
            vec![
                image_member("linear", linear_premultiplied),
                image_member("srgb", Encoding::SRGB_STRAIGHT_IN_RANGE),
            ],
            false,
        )
        .unwrap();
        let SlotType::Bundle { bundle, .. } = images.slot_type() else {
            panic!("a Bundle contract is a Bundle");
        };
        let callee = {
            let mut graph = HirGraph::new();
            let parameter = graph.add_node(HirParameterDyn::new(
                0,
                DataType::Slot(SlotType::bundle(bundle.clone())),
            ));
            let mut linear =
                HirBundleMember::new(bundle.clone(), &SlotId::new("linear").unwrap()).unwrap();
            linear.bundle.connect(parameter).unwrap();
            let linear = graph.add_node(linear);
            graph.set_output(linear);
            Callee::compiling("reads its linear image", graph)
        };
        let interface = Interface {
            inputs: vec![InputSlot::new(InputSlotContract::bundle(
                SlotId::new("images").unwrap(),
                images,
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("output").unwrap(),
                LeafType::COLOR_IMAGE,
                ProducedEncoding::AtRuntime,
            ))],
            functions: Vec::new(),
        };

        let mut graph = IrGraph::new();
        let mut produced = HirBundle::new(bundle);
        for id in ["linear", "srgb"] {
            let image = uninitialized(&mut graph, Stored::SRGB_U8_STRAIGHT);
            produced.input_pin(id).unwrap().connect(image).unwrap();
        }
        let produced = graph.add_node(produced);
        let mut call = HirCall::new(
            "call",
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap();
        call.input_pin("images").unwrap().connect(produced).unwrap();
        let call = graph.add_node(call);
        graph.set_output(call.output_pin().unwrap());
        let executable = codegen_blocking(&graph).unwrap();
        let conversions = executable
            .entry_function()
            .code
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::ConvertImage(_)))
            .count();
        assert_eq!(conversions, 1);
    }

    fn linear_premultiplied() -> Encoding {
        Encoding::color(
            Transfer::Linear,
            AlphaEncoding::Premultiplied,
            ColorRange::InRange,
        )
    }

    fn linear_premultiplied_f16() -> Stored {
        Stored::new(linear_premultiplied(), Format::F16).unwrap()
    }

    fn resized(graph: &mut IrGraph, image: impl IntoOutputPin) -> OutputPin<TypedAtConstruction> {
        let mut resized = HirResizeImage::new(image).unwrap();
        resized
            .placement
            .connect(graph.add_node(HirConstant::new(ResizePlacement::Fit)));
        resized
            .filter
            .connect(graph.add_node(HirConstant::new(InterpolationFilter::Linear)));
        resized
            .target_size
            .connect(graph.test_render_size_parameter());
        graph.add_node(resized)
    }

    fn image_conversions(graph: &IrGraph) -> usize {
        codegen_blocking(graph)
            .unwrap()
            .entry_function()
            .code
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::ConvertImage(_)))
            .count()
    }

    /// A producer's declared encoding is followed along the wires: a resize
    /// produces what it received once converted, so a second resize reading
    /// it needs no conversion of its own, not even one checked at runtime.
    #[test]
    fn a_reader_of_what_a_producer_declares_gets_no_conversion() {
        let mut graph = IrGraph::new();
        let image = uninitialized(&mut graph, Stored::SRGB_U8_STRAIGHT);
        let once = resized(&mut graph, image);
        let twice = resized(&mut graph, once);
        graph.set_output(twice);
        assert_eq!(image_conversions(&graph), 1, "only the first is converted");
    }

    /// The UiNode placing the call `converted_reading` builds.
    fn reader() -> NodeId {
        NodeId::new(0, 1)
    }

    /// A graph feeding an image in `arriving` to a call, placed by `reader()`,
    /// whose input accepts `accepts`, its conversions inserted, and their
    /// warnings.
    fn converted_reading(arriving: Stored, reads: Reads) -> (IrGraph, Vec<utils::Error>) {
        converted_reading_of(|graph| uninitialized(graph, arriving), reads)
    }

    /// [`converted_reading`] of what `image` adds to the graph.
    fn converted_reading_of(
        image: impl FnOnce(&mut IrGraph) -> OutputPin<TypedAtConstruction>,
        (accepts, format): Reads,
    ) -> (IrGraph, Vec<utils::Error>) {
        let mut input = InputSlotContract::new(
            SlotId::new("image").unwrap(),
            LeafType::COLOR_IMAGE,
            accepts,
        );
        if let Some(leaf) = input.leaf_mut() {
            leaf.storage = format;
        }
        let interface = Interface {
            inputs: vec![InputSlot::new(input)],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("output").unwrap(),
                LeafType::COLOR_IMAGE,
                ProducedEncoding::SameAs(SlotId::new("image").unwrap()),
            ))],
            functions: Vec::new(),
        };
        let callee = {
            let mut graph = HirGraph::new();
            let parameter = graph.add_node(HirParameterDyn::new(0, DataType::COLOR_IMAGE));
            graph.set_output(parameter);
            Callee::compiling("passes its image", graph)
        };
        let mut graph = IrGraph::new();
        let image = image(&mut graph);
        let mut call = HirCall::new(
            "call",
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap();
        call.call_site = Some(UiNodePath::of_ui_node(reader()));
        call.input_pin("image").unwrap().connect(image).unwrap();
        let call = graph.add_node(call).output_pin().unwrap();
        graph.set_output(call);
        let warnings = insert_conversions(&mut graph).unwrap();
        (graph, warnings)
    }

    fn warnings_reading(arriving: Stored, reads: Reads) -> Vec<utils::Error> {
        converted_reading(arriving, reads).1
    }

    /// Reads sRGB with straight alpha in `format`.
    fn srgb_straight(format: Format, range: AcceptedRange) -> Reads {
        let accepts = AcceptedEncodings::Color(ColorAccepts {
            color: Some(ColorParts {
                transfers: Part::List(vec![Transfer::Srgb]),
                alphas: Part::List(vec![AlphaEncoding::Straight]),
                range,
            }),
            radiance: None,
            alpha_removal: AlphaRemoval::default(),
            radiance_to_color: RadianceToColor::default(),
        });
        (
            accepts,
            Some(StorageRequirement::native(StorageFormats::One(format))),
        )
    }

    /// An overshoot clamped into a reader in [0, 1] only by its storage
    /// loses what it held, which is warned of; a reader whose effect needs
    /// [0, 1], or a sink, asks the clamp; a reader keeping floats keeps it.
    #[test]
    fn only_a_clamp_by_storage_alone_warns() {
        let overshoot = srgb_f16_overshoot();
        let in_8_bits = |range| srgb_straight(Format::UNORM8, range);
        let warnings = warnings_reading(
            overshoot,
            in_8_bits(AcceptedRange::InRange(ClampReason::Storage)),
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            warnings[0].find::<NodeId>(),
            Some(&reader()),
            "at its reader"
        );
        assert_eq!(
            warnings_reading(
                overshoot,
                (
                    AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE),
                    Some(StorageRequirement::native(StorageFormats::One(
                        Format::UNORM8
                    )))
                )
            )
            .len(),
            1
        );
        let sink = in_8_bits(AcceptedRange::InRange(ClampReason::Display));
        assert!(warnings_reading(overshoot, sink).is_empty());
        let floats = srgb_straight(Format::F32, AcceptedRange::Overshoot);
        assert!(warnings_reading(overshoot, floats).is_empty());
        let in_range = Stored::SRGB_U8_STRAIGHT;
        assert!(
            warnings_reading(
                in_range,
                in_8_bits(AcceptedRange::InRange(ClampReason::Storage))
            )
            .is_empty()
        );
    }

    /// How the conversion `converted_reading` inserted shows `Radiance` as a
    /// `Color`.
    fn radiance_shown(graph: &IrGraph) -> Option<RadianceToColor> {
        graph
            .nodes
            .iter()
            .find_map(|node| match node {
                IrNode::ConvertImage(conversion) if conversion.label.is_none() => {
                    Some(conversion.losses.radiance)
                }
                _ => None,
            })
            .expect("what arrives is converted")
    }

    /// `Radiance` read where a `Color` is is shown as its reader declares,
    /// tonemapped by default, into [0, 1], so loses nothing worth a warning;
    /// a `Color`, even overshooting, never is.
    #[test]
    fn radiance_into_a_color_reader_is_shown_as_the_reader_declares() {
        let radiance = Stored::working_radiance(AlphaEncoding::Straight);
        let floats = srgb_straight(Format::F16, AcceptedRange::Overshoot);
        let (graph, warnings) = converted_reading(radiance, floats.clone());
        assert!(warnings.is_empty());
        assert_eq!(radiance_shown(&graph), Some(RadianceToColor::Tonemap));
        let (AcceptedEncodings::Color(colors), format) = floats.clone() else {
            unreachable!()
        };
        let clamping = AcceptedEncodings::Color(ColorAccepts {
            radiance_to_color: RadianceToColor::Clamp,
            ..colors
        });
        let (graph, _) = converted_reading(radiance, (clamping, format));
        assert_eq!(radiance_shown(&graph), Some(RadianceToColor::Clamp));
        let overshoot = Stored::working_color(AlphaEncoding::Straight);
        let (graph, _) = converted_reading(overshoot, floats);
        assert_eq!(radiance_shown(&graph), None);
    }

    /// An image file's encoding is known only once it is read, its ValueType from
    /// what it is declared: one of `Radiance` read where `Color` is is
    /// tonemapped, a `Color` never is.
    #[test]
    fn only_an_image_declared_radiance_is_tonemapped_when_its_encoding_is_known_at_runtime() {
        let shown_of = |pixels| {
            let (graph, _) = converted_reading_of(
                |graph| {
                    let mut file = HirLoadImage::new();
                    file.pixels = pixels;
                    file.path
                        .connect(graph.add_node(HirConstant::new(PathValue::new("a.png"))));
                    graph.add_node(file).unwrap()
                },
                srgb_straight(Format::UNORM8, AcceptedRange::InRange(ClampReason::Storage)),
            );
            radiance_shown(&graph)
        };
        assert_eq!(
            shown_of(FilePixels::Radiance),
            Some(RadianceToColor::Tonemap)
        );
        assert_eq!(shown_of(FilePixels::Color), None);
    }

    /// A wire's own choice of how `Radiance` is shown as a `Color` is its
    /// conversion's, into what the reader accepts in [0, 1], which the pass
    /// then leaves alone: the reader's own way is not applied after it.
    #[test]
    fn a_wire_s_choice_overrides_the_reader_s() {
        let radiance = Stored::working_radiance(AlphaEncoding::Straight);
        let accepts = srgb_straight(Format::UNORM8, AcceptedRange::InRange(ClampReason::Storage));
        let (graph, _) = converted_reading_of(
            |graph| {
                let image = uninitialized(graph, radiance);
                convert_image_with(
                    graph,
                    image,
                    ResolvedConversion::of_reading(WireReading::RadianceToColor(
                        RadianceToColor::Clamp,
                    )),
                    LeafType::COLOR_IMAGE,
                    Stored::SRGB_U8_STRAIGHT,
                )
                .unwrap()
            },
            accepts,
        );
        let conversions: Vec<_> = graph
            .nodes
            .iter()
            .filter_map(|node| match node {
                IrNode::ConvertImage(conversion) => Some(conversion),
                _ => None,
            })
            .collect();
        let [wire] = conversions[..] else {
            panic!("only the wire converts: {conversions:?}");
        };
        assert_eq!(wire.losses.radiance, Some(RadianceToColor::Clamp));
        assert_eq!(wire.value_conversion, ResolvedValueConversion::default());
    }

    /// A callee's output declared the same as an input is what that input
    /// received after its conversion.
    #[test]
    fn a_call_output_the_same_as_an_input_is_what_it_received() {
        let input = InputSlotContract::new(
            SlotId::new("image").unwrap(),
            LeafType::COLOR_IMAGE,
            AcceptedEncodings::only(linear_premultiplied()),
        );
        let interface = Interface {
            inputs: vec![InputSlot::new(input)],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("output").unwrap(),
                LeafType::COLOR_IMAGE,
                ProducedEncoding::SameAs(SlotId::new("image").unwrap()),
            ))],
            functions: Vec::new(),
        };
        let callee = {
            let mut graph = HirGraph::new();
            let parameter = graph.add_node(HirParameterDyn::new(0, DataType::COLOR_IMAGE));
            graph.set_output(parameter);
            Callee::compiling("passes its image", graph)
        };
        let mut graph = IrGraph::new();
        let image = uninitialized(&mut graph, Stored::SRGB_U8_STRAIGHT);
        let mut call = HirCall::new(
            "call",
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap();
        call.input_pin("image").unwrap().connect(image).unwrap();
        let call = graph.add_node(call).output_pin().unwrap();
        let resized = resized(&mut graph, call);
        graph.set_output(resized);
        assert_eq!(
            image_conversions(&graph),
            1,
            "only the call's input is converted"
        );
    }

    fn srgb_f16_overshoot() -> Stored {
        let encoding = Encoding::color(
            Transfer::Srgb,
            AlphaEncoding::Straight,
            ColorRange::Overshoot,
        );
        Stored::new(encoding, Format::F16).unwrap()
    }

    /// A call of a scene rendering from `image` and `mask`, each accepting
    /// every sRGB straight `Color` as it is, its output their join
    /// (`ProducedEncoding::Join`), as an ISF filter's.
    fn joining_call(
        graph: &mut IrGraph,
        image: OutputPin<TypedAtConstruction>,
        mask: OutputPin<TypedAtConstruction>,
    ) -> OutputPin<TypedAtConstruction> {
        let input = |id: &str| {
            InputSlot::new(InputSlotContract::new(
                SlotId::new(id).unwrap(),
                LeafType::COLOR_IMAGE,
                AcceptedEncodings::Color(ColorAccepts {
                    color: Some(ColorParts {
                        transfers: Part::List(vec![Transfer::Srgb]),
                        alphas: Part::List(vec![AlphaEncoding::Straight]),
                        range: AcceptedRange::Overshoot,
                    }),
                    radiance: None,
                    alpha_removal: AlphaRemoval::default(),
                    radiance_to_color: RadianceToColor::default(),
                }),
            ))
        };
        let interface = Interface {
            inputs: vec![input("image"), input("mask")],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("output").unwrap(),
                LeafType::COLOR_IMAGE,
                ProducedEncoding::Join(vec![
                    SlotId::new("image").unwrap(),
                    SlotId::new("mask").unwrap(),
                ]),
            ))],
            functions: Vec::new(),
        };
        interface.signature().verify().unwrap();
        let callee = {
            let mut graph = HirGraph::new();
            let image = graph.add_node(HirParameterDyn::new(0, DataType::COLOR_IMAGE));
            graph.add_node(HirParameterDyn::new(1, DataType::COLOR_IMAGE));
            graph.set_output(image);
            Callee::compiling("masks its image", graph)
        };
        let mut call = HirCall::new(
            "join",
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap();
        call.input_pin("image").unwrap().connect(image).unwrap();
        call.input_pin("mask").unwrap().connect(mask).unwrap();
        graph.add_node(call).output_pin().unwrap()
    }

    fn uninitialized(graph: &mut IrGraph, stored: Stored) -> OutputPin<TypedAtConstruction> {
        let mut image = HirUninitializedImage::new(stored);
        image.size.connect(graph.test_render_size_parameter());
        graph.add_node(image)
    }

    /// The conversions `graph` holds that warn of a clamp at runtime, by
    /// the UiNode placing their reader.
    fn readers_warned_at_runtime(graph: &IrGraph) -> Vec<Option<NodeId>> {
        graph
            .nodes
            .iter()
            .filter_map(|node| match node {
                IrNode::ConvertImage(conversion) => conversion
                    .runtime_clamp_warning
                    .as_ref()
                    .map(|clamped| clamped.placed_by),
                _ => None,
            })
            .collect()
    }

    /// An output joining its inputs is their join once each is known: an
    /// 8-bit image joined with an overshooting one overshoots, which a
    /// reader in 8 bits clamps, warned of when compiling and not again at
    /// runtime.
    #[test]
    fn a_call_output_joining_known_inputs_is_resolved_when_compiling() {
        let in_8_bits = srgb_straight(Format::UNORM8, AcceptedRange::InRange(ClampReason::Storage));
        let (graph, warnings) = converted_reading_of(
            |graph| {
                let image = uninitialized(graph, Stored::SRGB_U8_STRAIGHT);
                let mask = uninitialized(graph, srgb_f16_overshoot());
                joining_call(graph, image, mask)
            },
            in_8_bits.clone(),
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].find::<NodeId>(), Some(&reader()));
        assert!(readers_warned_at_runtime(&graph).is_empty());
        let (_, in_range) = converted_reading_of(
            |graph| {
                let image = uninitialized(graph, Stored::SRGB_U8_STRAIGHT);
                let mask = uninitialized(graph, Stored::SRGB_U8_STRAIGHT);
                joining_call(graph, image, mask)
            },
            in_8_bits,
        );
        assert!(in_range.is_empty());
    }

    /// An output joining an input whose encoding only its data knows is known
    /// only at runtime: no warning when compiling, and the reader's
    /// conversion warns of a clamp at runtime, naming it.
    #[test]
    fn a_call_output_joining_an_input_known_at_runtime_warns_at_runtime() {
        let (graph, warnings) = converted_reading_of(
            |graph| {
                let image = uninitialized(graph, Stored::SRGB_U8_STRAIGHT);
                let mask = {
                    let mut file = HirLoadImage::new();
                    file.pixels = FilePixels::Color;
                    file.path
                        .connect(graph.add_node(HirConstant::new(PathValue::new("a.exr"))));
                    graph.add_node(file).unwrap()
                };
                joining_call(graph, image, mask)
            },
            srgb_straight(Format::UNORM8, AcceptedRange::InRange(ClampReason::Storage)),
        );
        assert!(warnings.is_empty());
        assert_eq!(readers_warned_at_runtime(&graph), [Some(reader())]);
    }

    /// An input sharing another's encoding is converted to what that one
    /// receives, though it accepts what arrives.
    #[test]
    fn inputs_sharing_an_encoding_agree_on_the_first_ones() {
        let accepts_both = AcceptedEncodings::List(vec![
            linear_premultiplied(),
            Encoding::SRGB_STRAIGHT_IN_RANGE,
        ]);
        let mut second = InputSlotContract::new(
            SlotId::new("second").unwrap(),
            LeafType::RADIANCE_IMAGE,
            accepts_both.clone(),
        );
        if let Some(leaf) = second.leaf_mut() {
            leaf.same_encoding_as = Some(SlotId::new("first").unwrap());
        }
        let interface = Interface {
            inputs: vec![
                InputSlot::new(InputSlotContract::new(
                    SlotId::new("first").unwrap(),
                    LeafType::RADIANCE_IMAGE,
                    accepts_both,
                )),
                InputSlot::new(second),
            ],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("output").unwrap(),
                LeafType::RADIANCE_IMAGE,
                ProducedEncoding::SameAs(SlotId::new("first").unwrap()),
            ))],
            functions: Vec::new(),
        };
        let callee = {
            let mut graph = HirGraph::new();
            let first = graph.add_node(HirParameterDyn::new(0, DataType::RADIANCE_IMAGE));
            graph.add_node(HirParameterDyn::new(1, DataType::RADIANCE_IMAGE));
            graph.set_output(first);
            Callee::compiling("blends", graph)
        };
        let mut graph = IrGraph::new();
        let mut call = HirCall::new(
            "call",
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap();
        for (input, encoding) in [
            ("first", linear_premultiplied_f16()),
            ("second", Stored::SRGB_U8_STRAIGHT),
        ] {
            let image = uninitialized(&mut graph, encoding);
            call.input_pin(input).unwrap().connect(image).unwrap();
        }
        let call = graph.add_node(call).output_pin().unwrap();
        graph.set_output(call);
        let executable = codegen_blocking(&graph).unwrap();
        let conversion = executable
            .entry_function()
            .code
            .operations
            .iter()
            .find_map(|operation| match operation {
                Operation::ConvertImage(conversion) => Some(conversion),
                _ => None,
            })
            .expect("the second image is converted");
        assert!(conversion.also_accepted.is_none());
    }

    /// An optional Bundle input none of whose parts needs a conversion is
    /// passed as it is, unrebuilt: one argument per part.
    #[test]
    fn an_optional_bundle_input_needing_no_conversion_passes_its_parts() {
        let number = |id: &str| {
            InputSlotContract::new(
                SlotId::new(id).unwrap(),
                LeafType::single(ValueType::Number),
                AcceptedEncodings::only(Encoding::Number),
            )
        };
        let numbers = BundleContract::new(vec![number("a"), number("b")], false)
            .unwrap()
            .optional();
        let numbers_type = DataType::Slot(numbers.slot_type());
        let SlotType::Bundle { bundle, .. } = numbers.slot_type() else {
            panic!("a Bundle contract is a Bundle");
        };
        let callee = {
            let mut graph = HirGraph::new();
            let parameter = graph.add_node(HirParameterDyn::new(0, numbers_type.clone()));
            let mut a =
                HirBundleMember::with_optional(bundle, &SlotId::new("a").unwrap(), true).unwrap();
            a.bundle.connect(parameter).unwrap();
            let a = graph.add_node(a);
            graph.set_output(a);
            Callee::compiling("reads its a", graph)
        };
        let interface = Interface {
            inputs: vec![InputSlot::new(InputSlotContract::bundle(
                SlotId::new("numbers").unwrap(),
                numbers,
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("output").unwrap(),
                LeafType::single(ValueType::Number).optional(),
                ProducedEncoding::Fixed(Held::Value(Encoding::Number)),
            ))],
            functions: Vec::new(),
        };

        let mut graph = IrGraph::new();
        let numbers = graph.add_node(HirParameterDyn::new(0, numbers_type));
        let mut call = HirCall::new(
            "call",
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap();
        call.input_pin("numbers").unwrap().connect(numbers).unwrap();
        let call = graph.add_node(call);
        graph.set_output(call.output_pin().unwrap());
        let mut converted = graph.clone();
        insert_conversions(&mut converted).unwrap();
        assert_eq!(
            converted.nodes.len(),
            graph.nodes.len(),
            "nothing is rebuilt"
        );
        let executable = codegen_blocking(&graph).unwrap();
        let call = executable
            .entry_function()
            .code
            .operations
            .iter()
            .find_map(|operation| match operation {
                Operation::Call(call) => Some(call),
                _ => None,
            })
            .unwrap();
        let arguments: Vec<Operand> = call
            .arguments
            .iter()
            .map(|argument| argument.from)
            .collect();
        assert_eq!(arguments, [Operand::Parameter(0), Operand::Parameter(1)]);
    }
}
