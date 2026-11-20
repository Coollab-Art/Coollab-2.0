//! The pass making every input's declaration a contract the compiler
//! satisfies: where what arrives at an input is not what it declares, it
//! inserts an explicit conversion IrNode before it, one per producer and
//! target, shared by every input needing it. An image arriving in an encoding
//! the input does not accept - a colour in another space, a direction mapped
//! into 8 bits where floats are read - is converted to the input's best
//! accepted one; one a pass reads above level 0 gets a mip chain built in
//! that encoding instead, which converts it too (`place_mip_chains`); a
//! value arriving at a uniform field of another kind than the field stores (a
//! date in a `vec4`, an enum in an `int`) to that kind. It runs once per
//! unit, after expansion and before codegen, in `compile_unit`, the only way
//! to codegen. See `254-Encodings as Contracts.md`.
//!
//! A Bundle input's parts accept encodings each: the pass first rebuilds one
//! a part of which needs a conversion member by member
//! (`rebundle_per_member`), each part then converted like a simple input.

use crate::convert::convert_to;
use crate::data_graph::DataNode;
use crate::ir::{
    DtnBundle, DtnBundleMember, DtnConstant, DtnConvertImage, IrGraph, IrNode, output_spec,
    place_mip_chains,
};
use crate::pin::{
    InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress, TypedAtConstruction,
};
use crate::uniform_field::authoring_data_type_of;
use runtime::operations::prelude::DataType;
use slots::prelude::{ColorValue, ImageEncodingValue, Value};
use slots::{
    Accepts, AlphaRemoval, Encoding, EncodingConversion, MemberPath, ProducerInputs, Shape,
    SimpleType, SlotId, SlotType, TypeKind, resolve_produced,
};
use std::collections::HashMap;
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// The pass the module's `//!` describes, on `graph`.
pub(crate) fn insert_conversions(graph: &mut IrGraph) -> Result<()> {
    place_mip_chains(graph)?;
    convert_encodings(graph)?;
    convert_uniform_fields(graph)
}

/// The encoding half of [`insert_conversions`].
fn convert_encodings(graph: &mut IrGraph) -> Result<()> {
    rebundle_per_member(graph)?;
    let mut conversions: HashMap<PendingConversion, OutputPin<TypedAtConstruction>> =
        HashMap::new();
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
                    pending.push((pin_index, conversion));
                }
            }
        }
        if !pending.is_empty() {
            // What its outputs produce follows its inputs, rewired now.
            known = ProducedEncodings::default();
        }
        for (pin_index, conversion) in pending {
            let converted = match conversions.get(&conversion) {
                Some(converted) => converted.clone(),
                None => {
                    let converted = add_conversion(graph, &conversion)?;
                    conversions.insert(conversion, converted.clone());
                    converted
                }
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
    }
    Ok(())
}

/// Feeds each uniform field taking another kind than it stores
/// (`UboField::value_kind`: a shader has no type for a date or an enum, so a
/// `vec4` or an `int` stores it) through a conversion to the kind it stores.
/// The uniform write then only narrows a value to its field's width.
// TODO(Compiler) an op-fusion pass would fold each conversion into the
// uniform write it feeds (`Op Fusion.md`).
fn convert_uniform_fields(graph: &mut IrGraph) -> Result<()> {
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
                .encoding;
            to_convert.push((buffer, field, producer, authoring_data_type_of(stored)));
        }
    }
    let mut conversions: HashMap<(OutputPinAddress, DataType), OutputPin<TypedAtConstruction>> =
        HashMap::new();
    for (buffer, field, producer, target) in to_convert {
        let key = (producer.address, target.clone());
        let converted = match conversions.get(&key) {
            Some(converted) => converted.clone(),
            None => {
                let converted = convert_to(graph, producer, target)?;
                conversions.insert(key, converted.clone());
                converted
            }
        };
        let Some(IrNode::UniformBuffer(uniform_buffer)) = graph.nodes.get_mut(buffer) else {
            return Err(internal_error!(
                "a uniform buffer moved while its fields were converted"
            ));
        };
        uniform_buffer.feed_converted(field, converted)?;
    }
    Ok(())
}

/// Rewires each Bundle input a part of which needs a conversion to a Bundle
/// rebuilt from its producer's members, whose simple member pins each accept
/// what their part does: its conversions are then inserted before those
/// pins, as before any simple input. What it adds lowers to no operation.
fn rebundle_per_member(graph: &mut IrGraph) -> Result<()> {
    // Rebuilding a Bundle from its producer's members changes no encoding.
    let mut known = ProducedEncodings::default();
    for consumer in 0..graph.nodes.len() {
        let mut splits = Vec::new();
        {
            let node = graph
                .nodes
                .get(consumer)
                .internal_context("an IrNode index out of the graph")?;
            for (pin_index, pin) in node.input_pins().iter().enumerate() {
                let data_type = pin.data_type();
                let (Some(wanted @ SlotType::Bundle { .. }), Some(from)) =
                    (data_type.as_slot(), pin.from())
                else {
                    continue;
                };
                if pin.accepts().is_empty() {
                    continue;
                }
                let matched = matched_paths(graph, from, wanted)?;
                if a_leaf_needs_a_conversion(graph, &mut known, *pin, from, &matched)? {
                    splits.push((
                        pin_index,
                        from,
                        wanted.clone(),
                        pin.accepts().to_vec(),
                        matched,
                    ));
                }
            }
        }
        for (pin_index, from, wanted, accepts, matched) in splits {
            let producer = OutputPin::new_typed(from, output_spec(&graph.nodes, from)?.data_type);
            let rebuilt = rebuilt_bundle(
                graph,
                producer,
                &wanted,
                &accepts,
                &matched,
                &MemberPath::root(),
            )?;
            let node = graph
                .nodes
                .get_mut(consumer)
                .internal_context("an IrNode index out of the graph")?;
            let mut pins = node.input_pins_mut();
            let pin = pins
                .get_mut(pin_index)
                .internal_context("an input pin out of its IrNode")?;
            pin.connect_dyn(rebuilt)?;
        }
    }
    Ok(())
}

/// A leaf of what a Bundle pin asks, and the leaf of what its producer
/// produces standing for it (`SlotType::matched_leaves`).
struct MatchedPath {
    wanted: MemberPath,
    wanted_type: SimpleType,
    produced: MemberPath,
}

/// The leaves of `wanted`, what a pin reading `from` asks, matched in what
/// `from` produces.
fn matched_paths(
    graph: &IrGraph,
    from: OutputPinAddress,
    wanted: &SlotType,
) -> Result<Vec<MatchedPath>> {
    let produced = output_spec(&graph.nodes, from)?.data_type;
    let matched = produced
        .as_slot()
        .and_then(|produced| produced.matched_leaves(wanted))
        .with_internal_context(|| format!("a {produced:?} plugged into a {wanted:?}"))?;
    let produced_paths = produced.as_slot().map(SlotType::leaves).unwrap_or_default();
    wanted
        .leaves()
        .into_iter()
        .zip(matched)
        .map(|((wanted, _), leaf)| {
            let (produced, _) = produced_paths
                .get(leaf.produced_index)
                .internal_context("a matched leaf out of its producer's")?;
            Ok(MatchedPath {
                wanted,
                wanted_type: leaf.wanted,
                produced: produced.clone(),
            })
        })
        .collect()
}

/// Whether a leaf of the Bundle `pin` reads from `from`, `matched`, needs a
/// conversion, as it would once rebuilt into a simple pin of its own.
fn a_leaf_needs_a_conversion(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    pin: &dyn InputPinView,
    from: OutputPinAddress,
    matched: &[MatchedPath],
) -> Result<bool> {
    let produced_type = output_spec(&graph.nodes, from)?.data_type;
    for leaf in matched {
        let Some((_, accepts)) = pin.accepts().iter().find(|(at, _)| *at == leaf.wanted) else {
            continue;
        };
        let conversion = leaf_conversion(&leaf.wanted_type, accepts, pin.name(), || {
            produced_encoding_read_as(graph, known, from, &produced_type, &leaf.produced)
        })?;
        if conversion.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `wanted`, a Bundle, rebuilt from the members of `producer` standing for
/// its own (`DtnBundleMember`) as `matched` found them, a simple one
/// accepting what `accepts` lists at its path under `path`. A part of an
/// optional Bundle is optional.
fn rebuilt_bundle(
    graph: &mut IrGraph,
    producer: OutputPin<TypedAtConstruction>,
    wanted: &SlotType,
    accepts: &[(MemberPath, Accepts)],
    matched: &[MatchedPath],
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
    let mut rebuilt = DtnBundle::with_optional(wanted_bundle.clone(), *optional);
    let depth = path.ids().len();
    for (pin, wanted_member) in rebuilt.members.iter_mut().zip(wanted_bundle.members()) {
        let member_path = path.then(&wanted_member.id);
        // The member of `producer` every leaf under the wanted one is in.
        let found = matched
            .iter()
            .find(|leaf| leaf.wanted.starts_with(&member_path))
            .and_then(|leaf| leaf.produced.ids().get(depth))
            .with_internal_context(|| {
                format!(
                    "a {produced_type:?} plugged into a {wanted:?}, which it has no `{}` of",
                    wanted_member.id
                )
            })?;
        let mut member =
            DtnBundleMember::with_optional(produced.clone(), found, *produced_optional)?;
        member.bundle.connect(producer.clone())?;
        let member = graph.add_node(member);
        match &wanted_member.slot_type {
            SlotType::Bundle { .. } => {
                let wanted_member_type = wanted_member.slot_type.clone().optional_if(*optional);
                let rebuilt_member = rebuilt_bundle(
                    graph,
                    member,
                    &wanted_member_type,
                    accepts,
                    matched,
                    &member_path,
                )?;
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
struct PendingConversion {
    from: OutputPinAddress,
    conversion: ImageConversion,
}

/// How an image input reads an image it does not accept as it is.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ImageConversion {
    /// The encoding it is converted to.
    pub(crate) target: Encoding,
    /// Passed through as they are: an image known only at runtime may already
    /// be in another encoding the input accepts.
    pub(crate) also_accepted: Vec<Encoding>,
    /// How it loses its alpha for a `target` without, as the input declares
    /// (`Accepts::alpha_removal`).
    pub(crate) alpha_removal: AlphaRemoval,
}

fn add_conversion(
    graph: &mut IrGraph,
    pending: &PendingConversion,
) -> Result<OutputPin<TypedAtConstruction>> {
    let image = OutputPin::new_typed(
        pending.from,
        output_spec(&graph.nodes, pending.from)?.data_type,
    );
    let target = graph.add_atomic(DtnConstant::new(ImageEncodingValue(
        pending.conversion.target,
    )));
    let mut conversion = DtnConvertImage::new();
    conversion.image.connect_dyn(image)?;
    conversion.target.connect(target);
    conversion.also_accepted = pending.conversion.also_accepted.clone();
    conversion.alpha_removal = pending.conversion.alpha_removal;
    Ok(graph.add_atomic(conversion).into_output_pin())
}

/// The conversion `pin` needs (`leaf_conversion`).
fn pending_conversion_of(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    pin: &dyn InputPinView,
) -> Result<Option<PendingConversion>> {
    // A Bundle's parts are rebuilt into simple pins first
    // (`rebundle_per_member`).
    let (Some(accepts), Some(from)) = (pin.root_accepts(), pin.from()) else {
        return Ok(None);
    };
    let Some(simple) = pin
        .data_type()
        .as_slot()
        .and_then(|slot_type| slot_type.as_simple().cloned())
    else {
        return Ok(None);
    };
    let conversion = leaf_conversion(&simple, accepts, pin.name(), || {
        produced_encoding(graph, known, from)
    })?;
    Ok(conversion.map(|conversion| PendingConversion { from, conversion }))
}

/// The conversion `pin`, which shares its encoding with `leader`
/// (`SimpleInput::same_encoding_as`), needs: to what `leader` receives once
/// converted, so the two agree - a blend's two layers. Only an image's
/// encoding can disagree; what `leader` receives must be known when
/// compiling, and accepted by `pin`.
fn pending_conversion_to_leader(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    pin: &dyn InputPinView,
    leader: &dyn InputPinView,
) -> Result<Option<PendingConversion>> {
    let is_image =
        |pin: &dyn InputPinView| pin.data_type().as_slot().is_some_and(SlotType::is_image);
    if !is_image(pin) || !is_image(leader) {
        return pending_conversion_of(graph, known, pin);
    }
    let (Some(from), Some(leader_from)) = (pin.from(), leader.from()) else {
        return Ok(None);
    };
    let agreed = match pending_conversion_of(graph, known, leader)? {
        Some(PendingConversion { conversion, .. }) if conversion.also_accepted.is_empty() => {
            Some(conversion.target)
        }
        Some(_) => None,
        None => produced_encoding(graph, known, leader_from)?,
    };
    let Some(agreed) = agreed else {
        return Err(unsupported_error!(
            "agreeing `{}` on the encoding of `{}`, known only at runtime",
            pin.name(),
            leader.name()
        ));
    };
    let accepts = pin
        .root_accepts()
        .with_internal_context(|| format!("the image `{}` accepts nothing", pin.name()))?;
    if accepts.conversion(&agreed.kind(), Some(&agreed)) != EncodingConversion::Accepted {
        return Err(internal_error!(
            "`{}` shares the encoding of `{}`, {agreed:?}, which it does not accept",
            pin.name(),
            leader.name()
        ));
    }
    let produced = produced_encoding(graph, known, from)?;
    if produced.is_some_and(|produced| produced.holds_as(&agreed)) {
        return Ok(None);
    }
    Ok(Some(PendingConversion {
        from,
        conversion: ImageConversion {
            target: agreed,
            also_accepted: Vec::new(),
            alpha_removal: accepts.alpha_removal(),
        },
    }))
}

/// The conversion an input of `simple` accepting `accepts`, named `name`,
/// needs when it reads an image in an encoding it does not accept
/// (`image_conversion`), the one of what feeds it being
/// `produced_encoding`. A colour value carries no encoding at runtime, so one
/// asked in another space, or premultiplied, is refused; one asked without
/// alpha is composited over black where a uniform is written, the only way
/// a value loses its alpha.
fn leaf_conversion(
    simple: &SimpleType,
    accepts: &Accepts,
    name: &str,
    produced_encoding: impl FnOnce() -> Result<Option<Encoding>>,
) -> Result<Option<ImageConversion>> {
    let kind = simple.kind();
    if simple.shape() == Shape::Image {
        return image_conversion(kind, accepts, name, produced_encoding()?.as_ref());
    }
    if !kind.is_color() {
        return Ok(None);
    }
    match accepts.conversion(kind, Some(&ColorValue::ENCODING)) {
        // A value's width narrows, and its alpha is composited over black,
        // at a uniform's write, nowhere else.
        EncodingConversion::To(target)
            if ColorValue::ENCODING.color_space() != target.color_space()
                || (ColorValue::ENCODING.alpha() != target.alpha() && target.has_alpha()) =>
        {
            Err(unsupported_error!(
                "converting a colour value from {:?} to {target:?}",
                ColorValue::ENCODING
            ))
        }
        // TODO(Color) a value without alpha of its own, or a wire policy
        // (`Policy::DropAlpha`), would carry the drop to the uniform's write.
        EncodingConversion::To(_) if accepts.alpha_removal() == AlphaRemoval::Drop => Err(
            unsupported_error!("dropping the alpha of a colour value at the input `{name}`"),
        ),
        EncodingConversion::Accepted | EncodingConversion::To(_) => Ok(None),
        EncodingConversion::AtRuntime => Err(unsupported_error!(
            "a colour value whose encoding is another input's"
        )),
    }
}

/// The conversion an image input named `name` accepting `accepts` needs when
/// what arrives - an image of `produced_kind` in `produced`, `None` when
/// known only at runtime - is not accepted; `None` when it is. The input
/// reads images of its accepted encodings' kind (a colour of what arrives'
/// range for one accepted part by part): an image of another kind is our
/// wiring bug.
pub(crate) fn image_conversion(
    produced_kind: &TypeKind,
    accepts: &Accepts,
    name: &str,
    produced: Option<&Encoding>,
) -> Result<Option<ImageConversion>> {
    // A colour accepted part by part is read in the range of what arrives:
    // an SDR colour, which 8 bits hold, where one arrives, though every IR
    // image pin is typed a colour of any range (`DtyImage`).
    let kind = match (accepts, produced) {
        (Accepts::List(listed), _) => listed.first().map_or(*produced_kind, Encoding::kind),
        (Accepts::Color(_), Some(produced)) if produced.kind().is_color() => produced.kind(),
        (Accepts::Color(_), _) if produced_kind.is_color() => *produced_kind,
        (Accepts::Color(_), _) => TypeKind::Color,
    };
    if let Some(produced) = produced
        && produced.kind() != kind
        && !(produced.kind().is_color() && kind.is_color())
    {
        return Err(internal_error!(
            "the input `{name}` reads images of {kind:?}, but receives one of {:?}",
            produced.kind()
        ));
    }
    let (target, also_accepted) = match accepts.conversion(&kind, produced) {
        EncodingConversion::Accepted => return Ok(None),
        EncodingConversion::To(target) => (target, Vec::new()),
        EncodingConversion::AtRuntime => match accepts.listed(&kind) {
            Some(listed) => {
                let (&best, others) = listed.split_first().with_internal_context(|| {
                    format!("the input `{name}` accepts no {kind:?} encoding")
                })?;
                let mut also_accepted = others.to_vec();
                // What arrives may be an SDR colour, which passes in an
                // encoding of its own range, 8 bits included.
                if let (Accepts::Color(_), TypeKind::Color) = (accepts, kind) {
                    also_accepted.extend(accepts.listed(&TypeKind::SdrColor).unwrap_or_default());
                }
                (best, also_accepted)
            }
            None => {
                return Err(unsupported_error!(
                    "an input whose encoding is another input's"
                ));
            }
        },
    };
    Ok(Some(ImageConversion {
        target,
        also_accepted,
        alpha_removal: accepts.alpha_removal(),
    }))
}

/// What [`produced_encoding`] found of each part of each output, while the
/// wiring it followed stays as it was: a pass rewiring an input starts a new
/// one. Each wire is followed once, however many inputs read through it.
#[derive(Default)]
pub(crate) struct ProducedEncodings(HashMap<(OutputPinAddress, MemberPath), Option<Encoding>>);

/// The encoding what `from` produces is in, when the compiler knows it;
/// `None` when only the data says, at runtime.
pub(crate) fn produced_encoding(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
) -> Result<Option<Encoding>> {
    produced_encoding_at(graph, known, from, &MemberPath::root())
}

/// `produced_encoding` of the leaf at `path` of what `from` produces, a
/// Bundle's members followed to what fills them, each found in its producer
/// as codegen finds it (`SlotType::matched_leaves`).
fn produced_encoding_at(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
    path: &MemberPath,
) -> Result<Option<Encoding>> {
    let key = (from, path.clone());
    if let Some(found) = known.0.get(&key) {
        return Ok(*found);
    }
    let found = followed_encoding_at(graph, known, from, path)?;
    known.0.insert(key, found);
    Ok(found)
}

/// [`produced_encoding_at`], followed along the wires.
fn followed_encoding_at(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
    path: &MemberPath,
) -> Result<Option<Encoding>> {
    let NodeIndex(index) = from.node;
    let node = graph
        .nodes
        .get(index)
        .internal_context("a pin wired to an IrNode out of the graph")?;
    match node {
        IrNode::BundleMember(member) => {
            let Some(bundle) = member.bundle.from else {
                return Ok(None);
            };
            let in_bundle = MemberPath::root().then(&member.member().id).joined(path);
            produced_encoding_read_as(graph, known, bundle, &member.bundle.data_type(), &in_bundle)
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
            produced_encoding_read_as(graph, known, from, &wanted, &rest)
        }
        // Every other IrNode declares what it produces on its output
        // (`OutputPinSpec::produces`), followed along the wires into it; a
        // part declared nowhere is known from its data alone (a file
        // decoded).
        node => {
            let spec = output_spec(&graph.nodes, from)?;
            let Some(produces) = spec
                .produces
                .iter()
                .find_map(|(at, produces)| (at == path).then_some(produces))
            else {
                return Ok(None);
            };
            let kind = spec
                .data_type
                .as_slot()
                .and_then(|slot_type| slot_type.member_type(path))
                .and_then(|member| member.as_simple().map(|simple| *simple.kind()));
            resolve_produced(
                produces,
                kind.as_ref(),
                path,
                &mut WiredInputs { graph, known, node },
            )
        }
    }
}

/// The input pins of `node`, an IrNode of `graph`, as what is wired into
/// them makes them: what [`resolve_produced`] reads of the producer it
/// resolves.
struct WiredInputs<'a> {
    graph: &'a IrGraph,
    known: &'a mut ProducedEncodings,
    node: &'a IrNode,
}

impl WiredInputs<'_> {
    /// Its pin `input`'s producer; `None` when unplugged, which codegen
    /// refuses.
    fn producer(&self, input: &SlotId) -> Result<Option<(OutputPinAddress, DataType)>> {
        let pins = self.node.input_pins();
        let pin = pins
            .iter()
            .find(|pin| pin.name() == input.as_str())
            .with_internal_context(|| {
                format!("an output produced as its input `{input}`, which it has no pin for")
            })?;
        Ok(pin.from().map(|from| (from, pin.data_type())))
    }
}

impl ProducerInputs for WiredInputs<'_> {
    fn received(&mut self, input: &SlotId, path: &MemberPath) -> Result<Option<Encoding>> {
        match self.producer(input)? {
            Some((from, wanted)) => {
                produced_encoding_read_as(self.graph, self.known, from, &wanted, path)
            }
            None => Ok(None),
        }
    }

    /// Known when a constant feeds it.
    fn held(&mut self, input: &SlotId) -> Result<Option<Encoding>> {
        let Some((from, _)) = self.producer(input)? else {
            return Ok(None);
        };
        let NodeIndex(index) = from.node;
        Ok(match self.graph.nodes.get(index) {
            Some(IrNode::Constant(constant)) => match &constant.value {
                Value::ImageEncoding(ImageEncodingValue(encoding)) => Some(*encoding),
                value => {
                    return Err(internal_error!(
                        "an encoding is read from a constant {value:?}"
                    ));
                }
            },
            Some(_) => None,
            None => return Err(internal_error!("a pin wired to an IrNode out of the graph")),
        })
    }
}

/// `produced_encoding_at` of the leaf at `path` of `wanted`, what a pin
/// reading `from` asks: the leaf of what `from` produces standing for it.
fn produced_encoding_read_as(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
    wanted: &DataType,
    path: &MemberPath,
) -> Result<Option<Encoding>> {
    match path_in_producer(graph, from, wanted, path)? {
        Some(produced_path) => produced_encoding_at(graph, known, from, &produced_path),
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
    let produced = output_spec(&graph.nodes, from)?.data_type;
    let (Some(produced), Some(wanted)) = (produced.as_slot(), wanted.as_slot()) else {
        return Ok(path.is_root().then(MemberPath::root));
    };
    let Some(index) = wanted.leaves().iter().position(|(at, _)| at == path) else {
        return Ok(None);
    };
    Ok(produced
        .matched_leaves(wanted)
        .and_then(|matched| matched.get(index).map(|leaf| leaf.produced_index))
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
    use runtime::operations::prelude::{
        DataType, DtyImage, InterpolationFilter, Operation, ResizePlacement,
    };
    use slots::{
        AlphaEncoding, BoundTypes, BundleContract, ColorSpace, FloatWidth, InputSlot,
        InputSlotContract, Interface, NormalizedWidth, OutputSlot, OutputSlotContract, Produces,
        SimpleType, SlotId,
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
            let function = codegen_blocking(&graph).unwrap();
            let has_conversion = function
                .entry_function()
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
            functions: Vec::new(),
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
        let mut call = DtnCall::new(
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
        let module = codegen_blocking(&graph).unwrap();
        let conversions = module
            .entry_function()
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::ConvertImage(_)))
            .count();
        assert_eq!(conversions, 1);
    }

    fn linear_premultiplied() -> Encoding {
        Encoding::SdrColor {
            width: NormalizedWidth::F16,
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Premultiplied,
        }
    }

    fn resized(graph: &mut IrGraph, image: impl IntoOutputPin) -> OutputPin<DtyImage> {
        let mut resized = DtnResizeImage::new();
        resized.image.connect_dyn(image.into_output_pin()).unwrap();
        resized
            .placement
            .connect(graph.add_node(DtnConstant::new(ResizePlacement::Fit)));
        resized
            .filter
            .connect(graph.add_node(DtnConstant::new(InterpolationFilter::Linear)));
        resized
            .target_size
            .connect(graph.test_render_size_parameter());
        graph.add_node(resized)
    }

    fn image_conversions(graph: &IrGraph) -> usize {
        codegen_blocking(graph)
            .unwrap()
            .entry_function()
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
        let mut image = DtnUninitializedImage::new(Encoding::SRGB_U8_STRAIGHT).unwrap();
        image.size.connect(graph.test_render_size_parameter());
        let image = graph.add_node(image);
        let once = resized(&mut graph, image);
        let twice = resized(&mut graph, once);
        graph.set_output(twice);
        assert_eq!(image_conversions(&graph), 1, "only the first is converted");
    }

    /// A callee's output declared the same as an input is what that input
    /// received after its conversion.
    #[test]
    fn a_call_output_the_same_as_an_input_is_what_it_received() {
        let input = InputSlotContract::new(
            SlotId::new("image").unwrap(),
            SimpleType::IMAGE,
            Accepts::only(linear_premultiplied()),
        );
        let interface = Interface {
            inputs: vec![InputSlot::new(input)],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("output").unwrap(),
                SimpleType::IMAGE,
                Produces::SameAs(SlotId::new("image").unwrap()),
            ))],
            functions: Vec::new(),
        };
        let callee = {
            let mut graph = DataGraph::new();
            let parameter = graph.add_node(DtnParameterDyn::new(0, DataType::IMAGE));
            graph.set_output(parameter);
            Callee::compiling("passes its image", graph)
        };
        let mut graph = IrGraph::new();
        let mut image = DtnUninitializedImage::new(Encoding::SRGB_U8_STRAIGHT).unwrap();
        image.size.connect(graph.test_render_size_parameter());
        let image = graph.add_node(image);
        let mut call = DtnCall::new(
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

    /// An input sharing another's encoding is converted to what that one
    /// receives, though it accepts what arrives.
    #[test]
    fn inputs_sharing_an_encoding_agree_on_the_first_ones() {
        let accepts_both = Accepts::List(vec![linear_premultiplied(), Encoding::SRGB_U8_STRAIGHT]);
        let mut second = InputSlotContract::new(
            SlotId::new("second").unwrap(),
            SimpleType::IMAGE,
            accepts_both.clone(),
        );
        if let Some(simple) = second.simple_mut() {
            simple.same_encoding_as = Some(SlotId::new("first").unwrap());
        }
        let interface = Interface {
            inputs: vec![
                InputSlot::new(InputSlotContract::new(
                    SlotId::new("first").unwrap(),
                    SimpleType::IMAGE,
                    accepts_both,
                )),
                InputSlot::new(second),
            ],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("output").unwrap(),
                SimpleType::IMAGE,
                Produces::SameAs(SlotId::new("first").unwrap()),
            ))],
            functions: Vec::new(),
        };
        let callee = {
            let mut graph = DataGraph::new();
            let first = graph.add_node(DtnParameterDyn::new(0, DataType::IMAGE));
            graph.add_node(DtnParameterDyn::new(1, DataType::IMAGE));
            graph.set_output(first);
            Callee::compiling("blends", graph)
        };
        let mut graph = IrGraph::new();
        let mut call = DtnCall::new(
            "call",
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap();
        for (input, encoding) in [
            ("first", linear_premultiplied()),
            ("second", Encoding::SRGB_U8_STRAIGHT),
        ] {
            let mut image = DtnUninitializedImage::new(encoding).unwrap();
            image.size.connect(graph.test_render_size_parameter());
            call.input_pin(input)
                .unwrap()
                .connect(graph.add_node(image))
                .unwrap();
        }
        let call = graph.add_node(call).output_pin().unwrap();
        graph.set_output(call);
        let module = codegen_blocking(&graph).unwrap();
        let conversion = module
            .entry_function()
            .operations
            .iter()
            .find_map(|operation| match operation {
                Operation::ConvertImage(conversion) => Some(conversion),
                _ => None,
            })
            .expect("the second image is converted");
        assert!(conversion.also_accepted.is_empty());
    }

    /// An optional Bundle input none of whose parts needs a conversion is
    /// passed as it is, unrebuilt: one argument per part.
    #[test]
    fn an_optional_bundle_input_needing_no_conversion_passes_its_parts() {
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
            let mut a =
                DtnBundleMember::with_optional(bundle, &SlotId::new("a").unwrap(), true).unwrap();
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
            functions: Vec::new(),
        };

        let mut graph = IrGraph::new();
        let numbers = graph.add_node(DtnParameterDyn::new(0, numbers_type));
        let mut call = DtnCall::new(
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
