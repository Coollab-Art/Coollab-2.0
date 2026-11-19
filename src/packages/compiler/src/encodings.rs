//! The pass making every encoding a contract the compiler satisfies: where a
//! colour arrives at an input in an encoding the input does not accept, it
//! inserts a conversion to the input's best accepted one. It runs once per
//! unit, after expansion and before codegen. See `254-Encodings as Contracts.md`.
//!
//! A Bundle input's parts accept encodings each: the pass first rebuilds it
//! member by member (`rebundle_per_member`), each part then converted like a
//! simple input.

use crate::data_graph::DataNode;
use crate::ir::{
    DtnBundle, DtnBundleMember, DtnConstant, DtnConvertImageEncoding, IrGraph, IrNode,
};
use crate::pin::{
    InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress, OutputPinSpec,
    TypedAtConstruction,
};
use runtime::operations::prelude::DataType;
use slots::prelude::{ColorValue, ImageEncodingValue};
use slots::{
    Accepts, Encoding, EncodingConversion, MemberMatch, MemberPath, Produces, Shape, SlotType,
    TypeKind,
};
use std::collections::HashMap;
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// Inserts the conversions `graph` needs: one before each input receiving a
/// colour image in an encoding it does not accept, shared by every input
/// needing the same conversion of the same image.
pub(crate) fn insert_conversions(graph: &mut IrGraph) -> Result<()> {
    rebundle_per_member(graph)?;
    let mut conversions: HashMap<Rewire, OutputPin<TypedAtConstruction>> = HashMap::new();
    // Only the nodes present before the conversions: they accept whatever
    // arrives.
    let original_count = graph.nodes.len();
    for consumer in 0..original_count {
        let mut rewires = Vec::new();
        {
            let node = graph
                .nodes
                .get(consumer)
                .internal_context("a node index out of the graph")?;
            for (pin_index, pin) in node.input_pins().iter().enumerate() {
                if let Some(rewire) = conversion_needed(graph, *pin)? {
                    rewires.push((pin_index, rewire));
                }
            }
        }
        for (pin_index, rewire) in rewires {
            let converted = match conversions.get(&rewire) {
                Some(converted) => converted.clone(),
                None => {
                    let converted = add_conversion(graph, &rewire)?;
                    conversions.insert(rewire, converted.clone());
                    converted
                }
            };
            let node = graph
                .nodes
                .get_mut(consumer)
                .internal_context("a node index out of the graph")?;
            let mut pins = node.input_pins_mut();
            let pin = pins
                .get_mut(pin_index)
                .internal_context("an input pin out of its node")?;
            pin.connect_dyn(converted)?;
        }
    }
    Ok(())
}

/// Rewires each Bundle input whose parts accept encodings to a Bundle rebuilt
/// from its producer's members, whose simple member pins each accept what
/// their part does: its conversions are then inserted before those pins, as
/// before any simple input. What it adds lowers to no operation.
fn rebundle_per_member(graph: &mut IrGraph) -> Result<()> {
    for consumer in 0..graph.nodes.len() {
        let mut splits = Vec::new();
        {
            let node = graph
                .nodes
                .get(consumer)
                .internal_context("a node index out of the graph")?;
            for (pin_index, pin) in node.input_pins().iter().enumerate() {
                let data_type = pin.data_type();
                let (Some(wanted @ SlotType::Bundle { .. }), Some(from)) =
                    (data_type.as_slot(), pin.from())
                else {
                    continue;
                };
                if !pin.accepts().is_empty() {
                    splits.push((pin_index, from, wanted.clone(), pin.accepts().to_vec()));
                }
            }
        }
        for (pin_index, from, wanted, accepts) in splits {
            let producer = OutputPin::new_typed(from, spec_at(graph, from)?.data_type);
            let rebuilt = rebuilt_bundle(graph, producer, &wanted, &accepts, &MemberPath::root())?;
            let node = graph
                .nodes
                .get_mut(consumer)
                .internal_context("a node index out of the graph")?;
            let mut pins = node.input_pins_mut();
            let pin = pins
                .get_mut(pin_index)
                .internal_context("an input pin out of its node")?;
            pin.connect_dyn(rebuilt)?;
        }
    }
    Ok(())
}

/// `wanted`, a Bundle, rebuilt from the members of `producer` standing for
/// its own (`DtnBundleMember`), a simple one accepting what `accepts` lists
/// at its path under `path`. A part of an optional Bundle is optional.
fn rebuilt_bundle(
    graph: &mut IrGraph,
    producer: OutputPin<TypedAtConstruction>,
    wanted: &SlotType,
    accepts: &[(MemberPath, Accepts)],
    path: &MemberPath,
) -> Result<OutputPin<TypedAtConstruction>> {
    let produced_type = producer.data_type();
    let (
        SlotType::Bundle {
            bundle: wanted_bundle,
            optional,
        },
        Some(SlotType::Bundle {
            bundle: produced,
            optional: produced_optional,
        }),
    ) = (wanted, produced_type.as_slot())
    else {
        return Err(internal_error!(
            "a {produced_type:?} plugged into a {wanted:?}"
        ));
    };
    let mut rebuilt = if *optional {
        DtnBundle::optional(wanted_bundle.clone())
    } else {
        DtnBundle::new(wanted_bundle.clone())
    };
    for (pin, wanted_member) in rebuilt.members.iter_mut().zip(wanted_bundle.members()) {
        let MemberMatch::Found(found) = produced.find(wanted_member) else {
            return Err(internal_error!(
                "a {produced_type:?} plugged into a {wanted:?}, which it has no `{}` of",
                wanted_member.id
            ));
        };
        let mut member = if *produced_optional {
            DtnBundleMember::of_optional(produced.clone(), &found.id)?
        } else {
            DtnBundleMember::new(produced.clone(), &found.id)?
        };
        member.bundle.connect(producer.clone())?;
        let member = graph.add_node(member);
        let member_path = path.then(&wanted_member.id);
        match &wanted_member.slot_type {
            SlotType::Bundle { .. } => {
                let wanted_member_type = if *optional {
                    wanted_member.slot_type.clone().optional()
                } else {
                    wanted_member.slot_type.clone()
                };
                let rebuilt_member =
                    rebuilt_bundle(graph, member, &wanted_member_type, accepts, &member_path)?;
                pin.connect(rebuilt_member)?;
            }
            SlotType::Simple(_) => {
                pin.connect(member)?;
                pin.accepts = accepts
                    .iter()
                    .filter(|(at, _)| *at == member_path)
                    .map(|(_, accepted)| (MemberPath::root(), accepted.clone()))
                    .collect();
            }
        }
    }
    Ok(graph.add_node(rebuilt))
}

/// A conversion to insert before an input.
#[derive(PartialEq, Eq, Hash)]
struct Rewire {
    from: OutputPinAddress,
    target: Encoding,
    /// Passed through as they are: an image known only at runtime may already
    /// be in another encoding the input accepts.
    also_accepted: Vec<Encoding>,
}

fn add_conversion(graph: &mut IrGraph, rewire: &Rewire) -> Result<OutputPin<TypedAtConstruction>> {
    let image = OutputPin::new_typed(rewire.from, spec_at(graph, rewire.from)?.data_type);
    let target = graph.add_atomic(DtnConstant::new(ImageEncodingValue(rewire.target)));
    let mut conversion = DtnConvertImageEncoding::new();
    conversion.image.connect_dyn(image)?;
    conversion.target.connect(target);
    conversion.also_accepted = rewire.also_accepted.clone();
    Ok(graph.add_atomic(conversion).into_output_pin())
}

/// The conversion `pin` needs, when it reads a colour image in an encoding it
/// does not accept. A colour value carries no encoding at runtime, so one
/// arriving in another space or alpha is refused.
fn conversion_needed(graph: &IrGraph, pin: &dyn InputPinView) -> Result<Option<Rewire>> {
    // A Bundle's parts are rebuilt into simple pins first
    // (`rebundle_per_member`).
    let accepts = pin
        .accepts()
        .iter()
        .find_map(|(path, accepts)| path.is_root().then_some(accepts));
    let (Some(accepts), Some(from)) = (accepts, pin.from()) else {
        return Ok(None);
    };
    let Some(simple) = pin
        .data_type()
        .as_slot()
        .and_then(|slot_type| slot_type.as_simple().cloned())
    else {
        return Ok(None);
    };
    let kind = simple.kind();
    if !matches!(kind, TypeKind::SdrColor | TypeKind::Color) {
        return Ok(None);
    }
    if simple.shape() != Shape::Image {
        return match accepts.conversion(kind, Some(&ColorValue::ENCODING)) {
            // A value's width narrows at a uniform's write, nowhere else.
            EncodingConversion::To(target)
                if !ColorValue::ENCODING.has_same_space_and_alpha(&target) =>
            {
                Err(unsupported_error!(
                    "converting a colour value from {:?} to {target:?}",
                    ColorValue::ENCODING
                ))
            }
            EncodingConversion::Accepted | EncodingConversion::To(_) => Ok(None),
            EncodingConversion::AtRuntime => Err(unsupported_error!(
                "a colour value whose encoding is another input's"
            )),
        };
    }
    // TODO(Slots) read what each producer's output spec declares
    // (`OutputPinSpec::produces`), following `SameAs` and `NamedBy` along the
    // wires, instead of knowing a few node kinds: a pass, a resize and a
    // conversion know theirs too, and are checked at runtime until then.
    let (target, also_accepted) =
        match accepts.conversion(kind, produced_encoding(graph, from)?.as_ref()) {
            EncodingConversion::Accepted => return Ok(None),
            EncodingConversion::To(target) => (target, Vec::new()),
            EncodingConversion::AtRuntime => match accepts.listed(kind) {
                Some(listed) => {
                    let (&best, others) = listed.split_first().with_internal_context(|| {
                        format!("the input `{}` accepts no {kind:?} encoding", pin.name())
                    })?;
                    (best, others.to_vec())
                }
                None => {
                    return Err(unsupported_error!(
                        "an input whose encoding is another input's"
                    ));
                }
            },
        };
    Ok(Some(Rewire {
        from,
        target,
        also_accepted,
    }))
}

/// The spec of the output `from` names.
fn spec_at(graph: &IrGraph, from: OutputPinAddress) -> Result<OutputPinSpec> {
    let NodeIndex(index) = from.node;
    graph
        .nodes
        .get(index)
        .internal_context("a pin wired to a node out of the graph")?
        .output_pin_specs()
        .into_iter()
        .nth(from.output)
        .internal_context("a wire from an output out of its node")
}

/// The encoding what `from` produces is in, when the compiler knows it;
/// `None` when only the data says, at runtime.
fn produced_encoding(graph: &IrGraph, from: OutputPinAddress) -> Result<Option<Encoding>> {
    produced_encoding_at(graph, from, &MemberPath::root())
}

/// `produced_encoding` of the leaf at `path` of what `from` produces, a
/// Bundle's members followed to what fills them, each found in its producer
/// as codegen finds it (`SlotType::leaves_standing_for`).
fn produced_encoding_at(
    graph: &IrGraph,
    from: OutputPinAddress,
    path: &MemberPath,
) -> Result<Option<Encoding>> {
    let NodeIndex(index) = from.node;
    let node = graph
        .nodes
        .get(index)
        .internal_context("a pin wired to a node out of the graph")?;
    Ok(match node {
        IrNode::UninitializedImage(image) if path.is_root() => Some(image.encoding),
        IrNode::FlatColorImage(_) if path.is_root() => Some(Encoding::SRGB_U8_STRAIGHT),
        IrNode::Call(_) => spec_at(graph, from)?
            .produces
            .into_iter()
            .find_map(|(at, produces)| match produces {
                Produces::Fixed(encoding) if at == *path => Some(encoding),
                _ => None,
            }),
        IrNode::BundleMember(member) => {
            let Some(bundle) = member.bundle.from else {
                return Ok(None);
            };
            let in_bundle = MemberPath::root().then(&member.member().id).joined(path);
            return produced_encoding_read_as(
                graph,
                bundle,
                &member.bundle.data_type(),
                &in_bundle,
            );
        }
        IrNode::Bundle(bundle) => {
            let filled_by = path.split_first().and_then(|(first, rest)| {
                let pin = bundle
                    .members
                    .iter()
                    .find(|pin| pin.name == first.as_str())?;
                Some((pin.from?, pin.data_type(), rest))
            });
            let Some((from, wanted, rest)) = filled_by else {
                return Ok(None);
            };
            return produced_encoding_read_as(graph, from, &wanted, &rest);
        }
        // What every other node makes is known from its data alone: a file
        // decoded, a pass rendering into what its attachment holds.
        _ => None,
    })
}

/// `produced_encoding_at` of the leaf at `path` of `wanted`, what a pin
/// reading `from` asks: the leaf of what `from` produces standing for it.
fn produced_encoding_read_as(
    graph: &IrGraph,
    from: OutputPinAddress,
    wanted: &DataType,
    path: &MemberPath,
) -> Result<Option<Encoding>> {
    match path_in_producer(graph, from, wanted, path)? {
        Some(produced_path) => produced_encoding_at(graph, from, &produced_path),
        None => Ok(None),
    }
}

/// `path`, a leaf of `wanted`, as the path of the leaf of what `from`
/// produces standing for it; `None` when none does.
fn path_in_producer(
    graph: &IrGraph,
    from: OutputPinAddress,
    wanted: &DataType,
    path: &MemberPath,
) -> Result<Option<MemberPath>> {
    let produced = spec_at(graph, from)?.data_type;
    let (Some(produced), Some(wanted)) = (produced.as_slot(), wanted.as_slot()) else {
        return Ok(path.is_root().then(MemberPath::root));
    };
    let Some(index) = wanted.leaves().iter().position(|(at, _)| at == path) else {
        return Ok(None);
    };
    Ok(produced
        .leaves_standing_for(wanted)
        .and_then(|standing_for| standing_for.get(index).copied())
        .and_then(|leaf| produced.leaves().into_iter().nth(leaf))
        .map(|(at, _)| at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Callee;
    use crate::data_graph::DataGraph;
    use crate::ir::{DtnCall, DtnConstant, DtnParameterDyn, DtnResizeImage, DtnUninitializedImage};
    use crate::test_utils::codegen_blocking;
    use runtime::operations::UpdateRate;
    use runtime::operations::prelude::Operand;
    use runtime::operations::prelude::{DataType, InterpolationFilter, Operation, ResizePlacement};
    use slots::{
        AlphaEncoding, BundleContract, ColorSpace, FloatWidth, InputSlot, InputSlotContract,
        Interface, NormalizedWidth, OutputSlot, OutputSlotContract, SimpleType, SlotId,
    };

    /// An image arriving in an encoding its reader accepts goes straight in;
    /// another gets a conversion, and the graph still codegens.
    #[test]
    fn a_conversion_is_inserted_only_on_a_mismatch() {
        let linear_premultiplied = Encoding::SdrColor {
            width: NormalizedWidth::F16,
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Premultiplied,
        };
        for (arriving, converts) in [
            (linear_premultiplied, false),
            (Encoding::SRGB_U8_STRAIGHT, true),
        ] {
            let mut graph = IrGraph::new();
            let mut image = DtnUninitializedImage::new(arriving).unwrap();
            image.size.connect(graph.test_render_size_parameter());
            let image = graph.add_node(image);
            let mut resized = DtnResizeImage::new();
            resized.image.connect(image);
            resized
                .placement
                .connect(graph.add_node(DtnConstant::new(ResizePlacement::Fit)));
            resized
                .filter
                .connect(graph.add_node(DtnConstant::new(InterpolationFilter::Linear)));
            resized
                .target_size
                .connect(graph.test_render_size_parameter());
            let resized = graph.add_node(resized);
            graph.set_output(resized);
            insert_conversions(&mut graph).unwrap();
            let function = codegen_blocking(&graph).unwrap();
            let has_conversion = function
                .entry_function()
                .operations
                .iter()
                .any(|operation| matches!(operation, Operation::ConvertImageEncoding(_)));
            assert_eq!(has_conversion, converts);
        }
    }

    /// Each part of a Bundle input is converted as its own contract says: of
    /// two sRGB images, only the one read as linear light is converted.
    #[test]
    fn a_bundle_input_converts_each_part_as_it_accepts() {
        let linear_premultiplied = Encoding::SdrColor {
            width: NormalizedWidth::F16,
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Premultiplied,
        };
        let image_member = |id: &str, accepted: Encoding| {
            InputSlotContract::new(
                SlotId::new(id).unwrap(),
                SimpleType::IMAGE,
                Accepts::List(vec![accepted]),
            )
        };
        let images = BundleContract::new(
            vec![
                image_member("linear", linear_premultiplied),
                image_member("srgb", Encoding::SRGB_U8_STRAIGHT),
            ],
            false,
        )
        .unwrap();
        let SlotType::Bundle { bundle, .. } = images.slot_type() else {
            panic!("a Bundle contract is a Bundle");
        };
        let callee = {
            let mut graph = DataGraph::new();
            let parameter = graph.add_node(DtnParameterDyn::new(
                0,
                DataType::Slot(SlotType::bundle(bundle.clone())),
            ));
            let mut linear =
                DtnBundleMember::new(bundle.clone(), &SlotId::new("linear").unwrap()).unwrap();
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
                SimpleType::IMAGE,
                Produces::AtRuntime,
            ))],
        };

        let mut graph = IrGraph::new();
        let mut produced = DtnBundle::new(bundle);
        for id in ["linear", "srgb"] {
            let mut image = DtnUninitializedImage::new(Encoding::SRGB_U8_STRAIGHT).unwrap();
            image.size.connect(graph.test_render_size_parameter());
            produced
                .input_pin(id)
                .unwrap()
                .connect(graph.add_node(image))
                .unwrap();
        }
        let produced = graph.add_node(produced);
        let mut call = DtnCall::new("call", &interface, callee, UpdateRate::EveryFrame);
        call.input_pin("images").unwrap().connect(produced).unwrap();
        let call = graph.add_node(call);
        graph.set_output(call.output_pin().unwrap());
        insert_conversions(&mut graph).unwrap();
        let module = codegen_blocking(&graph).unwrap();
        let conversions = module
            .entry_function()
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::ConvertImageEncoding(_)))
            .count();
        assert_eq!(conversions, 1);
    }

    /// An optional Bundle input is rebuilt member by member like any other,
    /// each part optional: the call still passes one argument per part.
    #[test]
    fn an_optional_bundle_input_is_rebuilt_per_member() {
        let number = |id: &str| {
            InputSlotContract::new(
                SlotId::new(id).unwrap(),
                SimpleType::single(TypeKind::Number),
                Accepts::List(vec![Encoding::Number(FloatWidth::F32)]),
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
            let mut graph = DataGraph::new();
            let parameter = graph.add_node(DtnParameterDyn::new(0, numbers_type.clone()));
            let mut a = DtnBundleMember::of_optional(bundle, &SlotId::new("a").unwrap()).unwrap();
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
                SimpleType::single(TypeKind::Number).optional(),
                Produces::Fixed(Encoding::Number(FloatWidth::F32)),
            ))],
        };

        let mut graph = IrGraph::new();
        let numbers = graph.add_node(DtnParameterDyn::new(0, numbers_type));
        let mut call = DtnCall::new("call", &interface, callee, UpdateRate::EveryFrame);
        call.input_pin("numbers").unwrap().connect(numbers).unwrap();
        let call = graph.add_node(call);
        graph.set_output(call.output_pin().unwrap());
        insert_conversions(&mut graph).unwrap();
        let module = codegen_blocking(&graph).unwrap();
        let call = module
            .entry_function()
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
