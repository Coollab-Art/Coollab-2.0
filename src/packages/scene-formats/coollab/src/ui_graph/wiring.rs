use super::place::SceneLowering;
use super::{UiNode, UiNodeIndex, interface_of};
use crate::function_output_name;
use crate::ui_node_kind::image_working_encoding;
use compiler::hir_graph::HirGraph;
use compiler::image::flat_color_image;
use compiler::ir::ValueFunctionType;
use compiler::ir::{HirBundle, HirBundleMember};
use compiler::pin::{
    InputPinGroup, OutputPin, OutputPins, PinType, TypedAtConstruction, produced_slot_type,
};
use compiler::{
    convert_function_with, convert_image_with, convert_with, plug_unwired_image_inputs_with,
    plug_unwired_value_inputs_with_stored_reads,
};
use runtime::operations::prelude::{DataType, DtyColorImage};
use runtime::{NodeId, ValueKey};
use scene_format::SceneId;
use slots::prelude::ColorValue;
use slots::{
    Accepts, Application, Bundle, Carrier, Conversion, ConvertedInto, Form, InputSlotContract,
    Interface, LeafType, Member, OutputSlotContract, PassedAsFunction, Plug, PlugEnd, PlugTo,
    ResolvedConversion, SlotId, SlotPath, SlotType, plug, refusal_error,
};
use std::collections::{BTreeMap, BTreeSet};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// Connects the inputs of `node` as `wiring` wires them, then plugs those
/// left unwired - all but those playing a role, which `HirGraph::add_node` forwards. Also the
/// warnings of its wires (a chosen conversion no longer offered).
pub(super) fn connect_and_plug(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    wiring: &NodeWires,
) -> Result<Vec<Error>> {
    let warnings = connect_inputs(graph, node, wiring)?;
    plug_unwired(graph, node, wiring)?;
    Ok(warnings)
}

/// Plugs the inputs of `node` left unwired, but the roles it reads: an image transparent, a value
/// read from the value store.
pub(super) fn plug_unwired(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    wiring: &NodeWires,
) -> Result<()> {
    plug_unwired_image_inputs_with(graph, node, |graph, _| unwired_image(graph))?;
    plug_unwired_value_inputs_with_stored_reads(graph, node, |pin| {
        Ok(wiring.unwired_input_key(SlotPath::of_slot(SlotId::new(pin)?)))
    })
}

/// What an image input nothing is wired into reads: transparent at the
/// render size, as every scene's background is.
pub(super) fn unwired_image(graph: &mut HirGraph) -> OutputPin<DtyColorImage> {
    let size = graph.render_size();
    flat_color_image(graph, size, ColorValue::TRANSPARENT)
}

/// What a wire into a UiNode carries: its producer, what the output it
/// comes from declares, and the conversion chosen on it.
#[derive(Debug, Clone)]
pub(super) struct Wire {
    pub(super) producer: OutputPin<TypedAtConstruction>,
    from_contract: Option<OutputSlotContract>,
    conversion: Option<Conversion>,
    /// The Brick it comes from as the function of its role inputs, which a reader of such a
    /// function takes in place of its single value.
    passed_as_function: Option<PassedAsFunction>,
    /// The output of the Brick's graph computing that function, where it can be passed as one
    /// ([`function_output_name`]).
    function_output: Option<OutputPin<TypedAtConstruction>>,
}

impl SceneLowering<'_> {
    /// What each wire into the UiNode at `index` carries, by the input or member it plugs into.
    pub(super) fn wires_into(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
    ) -> Result<BTreeMap<SlotPath, Wire>> {
        let mut wired = BTreeMap::new();
        for connection in (self.ui_graph.connections.iter()).filter(|wire| wire.to == index) {
            let outputs = self
                .built(connection.from)
                .internal_context("it is fed by a node that has not been built yet")?;
            let producer = output_at(graph, outputs, &connection.from_output)
                .with_context(|| format!("reading the wire into '{}'", connection.to_input))?;
            let from_node = self.ui_node(connection.from)?;
            let from_interface = interface_of(&from_node.kind, self.scenes)?;
            let passed_as_function = (connection.from_output.member.is_root())
                .then(|| {
                    from_interface.passed_as_function(&from_node.instance_label, |input| {
                        self.wired_type(connection.from, input)
                    })
                })
                .flatten();
            let function_output = {
                let name = function_output_name(connection.from_output.slot.as_str());
                (outputs.iter())
                    .find(|(output, _)| **output == name)
                    .map(|(_, function)| function.clone())
            };
            wired.insert(
                connection.to_input.clone(),
                Wire {
                    producer,
                    from_contract: from_interface
                        .output_contract_at(&connection.from_output)
                        .cloned(),
                    conversion: connection.conversion,
                    passed_as_function,
                    function_output,
                },
            );
        }
        Ok(wired)
    }

    /// The type of what is wired whole into the input `input` of the UiNode at `index`, already
    /// placed: what its placement reads.
    fn wired_type(&self, index: UiNodeIndex, input: &SlotId) -> Option<SlotType> {
        let connection = (self.ui_graph.connections.iter()).find(|connection| {
            connection.to == index
                && connection.to_input.slot == *input
                && connection.to_input.member.is_root()
        })?;
        let (_, producer) = (self.built(connection.from)?.iter())
            .find(|(output, _)| *output == connection.from_output.slot.as_str())?;
        produced_slot_type(producer)
    }
}

/// Connects each input of `node` that `wiring` wires or composes: from its
/// wire, through its conversion, or composed from its members' wires and
/// its rest. Errs on a wire into an input or member its scene no longer
/// declares, or one `slots::plug` refuses; also the warnings of its wires.
pub(super) fn connect_inputs(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    wiring: &NodeWires,
) -> Result<Vec<Error>> {
    let mut warnings = Vec::new();
    let (wired, composed) = (wiring.wired, &wiring.composed);
    let slots_to_connect: BTreeSet<SlotPath> = wired
        .keys()
        .chain(composed)
        .map(|path| SlotPath::of_slot(path.slot.clone()))
        .collect();
    for input in slots_to_connect {
        let pin_type = (node.input_pin(input.slot.as_str()).ok()).map(|pin| pin.pin_type());
        let Some(slot_type) = pin_type.as_ref().and_then(PinType::slot_type) else {
            if !wired.keys().any(|path| path.is_at_or_within(&input)) {
                continue; // Only split: nothing to move.
            }
            return Err(user_error!("it has no input '{input}'").fix(
                "its file no longer declares that input: move the wire to another input, or remove it",
            ));
        };
        for path in wired.keys().filter(|path| path.is_at_or_within(&input)) {
            if slot_type.member_type(&path.member).is_none() {
                return Err(user_error!("its input '{input}' has no member '{path}'")
                    .fix("its file no longer declares that member: move the wire to another pin, or remove it"));
            }
        }
        let producer = match &slot_type {
            SlotType::Bundle { bundle, optional } if composed.contains(&input) => Some(compose(
                graph,
                wiring,
                &input,
                bundle,
                *optional,
                None,
                &mut warnings,
            )?),
            _ => match wired.get(&input) {
                Some(wire) => {
                    let target = Target {
                        slot_type: &slot_type,
                        contract: wiring.interface.input_contract_at(&input),
                        accepts: node
                            .input_pins()
                            .into_iter()
                            .find(|pin| pin.name() == input.slot.as_str())
                            .and_then(|pin| pin.root_accepts().cloned()),
                        reads_function_type: match &pin_type {
                            Some(PinType::ValueFunction(function)) => Some(function),
                            Some(PinType::Data(_)) | None => None,
                        },
                    };
                    let (converted, warning) = converted_producer(graph, wire, &target, &input)?;
                    warnings.extend(warning);
                    Some(converted)
                }
                None => None,
            },
        };
        if let Some(producer) = producer {
            node.input_pin(input.slot.as_str())?
                .connect(producer)
                .fix(format!(
                    "remove the wire into '{input}', or plug in an output of the type it expects"
                ))?;
        }
    }
    Ok(warnings)
}

/// What split inputs are composed from: the producers wired into the UiNode,
/// by the input or member they plug into, and the inputs and members
/// composed from their members.
pub(super) struct NodeWires<'a> {
    /// The authored scene and the UiNode: what keys the values of its inputs
    /// and members left unwired.
    scene: SceneId,
    node: NodeId,
    /// Its scene's: what each input and member declares of the values it
    /// takes.
    interface: &'a Interface,
    wired: &'a BTreeMap<SlotPath, Wire>,
    composed: BTreeSet<SlotPath>,
}

impl<'a> NodeWires<'a> {
    /// What `wired` wires into `ui_node`, of the scene `lowering` lowers, placing a scene of
    /// `interface`: a wire into a member composes every Bundle above it, split or not.
    pub(super) fn new(
        lowering: &SceneLowering,
        ui_node: &UiNode,
        interface: &'a Interface,
        wired: &'a BTreeMap<SlotPath, Wire>,
    ) -> Self {
        let composed = (ui_node.split_inputs.iter().cloned())
            .chain(wired.keys().flat_map(ancestors))
            .collect();
        Self {
            scene: lowering.ui_graph.scene,
            node: ui_node.id,
            interface,
            wired,
            composed,
        }
    }

    /// The entry of the value store the input or member `slot` reads while
    /// nothing is wired into it.
    fn unwired_input_key(&self, slot: SlotPath) -> ValueKey {
        ValueKey::UnwiredNodeInput {
            scene: self.scene,
            node: self.node,
            slot,
        }
    }
}

/// The input or member a wire plugs into, as its conversion needs it.
pub(super) struct Target<'a> {
    pub(super) slot_type: &'a SlotType,
    /// What its scene declares of it, when found: its domain, its options,
    /// how it loses alpha.
    pub(super) contract: Option<&'a InputSlotContract>,
    /// What it accepts, for an image: the encoding a conversion makes.
    pub(super) accepts: Option<Accepts>,
    /// The function its code calls what is wired into it as, for an input of code: what a
    /// ValueFunction wired into it is converted to.
    pub(super) reads_function_type: Option<&'a ValueFunctionType>,
}

/// `wire`'s producer as `target`, at `path`, reads it: through the
/// conversion `slots::plug` offers, as the wire chose it, or each part's
/// default where it chose nothing or what it chose is no longer offered,
/// which is a warning. One the compiler inserts by itself - a subtype's -
/// is left to `insert_conversions`, as everywhere; a ValueFunction's is composed into the shader
/// of what reads it (`convert_function_with`). An input of code is plugged as it declares, one
/// value of it, whatever function its placement applies to it. A user error, naming its
/// quick fixes, on a wire `plug` refuses.
pub(super) fn converted_producer(
    graph: &mut HirGraph,
    wire: &Wire,
    target: &Target,
    path: &SlotPath,
) -> Result<(OutputPin<TypedAtConstruction>, Option<Error>)> {
    let unchanged = Ok((wire.producer.clone(), None));
    let Some(plugged) = plugged_types(wire, target) else {
        return unchanged;
    };
    let from = PlugEnd {
        passed_as_function: wire.passed_as_function.as_ref(),
        ..PlugEnd::of_output(&plugged.from, wire.from_contract.as_ref())
    };
    let to = PlugTo::of_input(&plugged.into, target.contract);
    let offer = match plug(from, to) {
        Plug::Allowed(offer) => offer,
        Plug::Refused(refusal) => {
            return Err(refusal_error(
                &plugged.from,
                &plugged.into,
                &path.to_string(),
                &refusal,
            ));
        }
    };
    if offer.application() == Application::AsFunction {
        let function = (wire.function_output.clone())
            .internal_context("the Brick passed as a function has no output computing it")?;
        return Ok((function, None));
    }
    if !plugged.is_converted {
        return unchanged;
    }
    let applied = offer.applied(wire.conversion.as_ref());
    let warning = applied.fell_back().then(|| {
        user_error!("the conversion chosen on the wire into '{path}' no longer fits its types, and is back to its default")
            .fix("choose it again on the wire")
    });
    let choice = applied.conversion();
    if offer.is_implicit(choice) {
        return Ok((wire.producer.clone(), warning));
    }
    let conversion = offer.resolved(choice)?;
    let converted = match (wire.producer.pin_type(), target.reads_function_type) {
        (PinType::ValueFunction(_), Some(function)) => {
            convert_function_with(graph, wire.producer.clone(), function.clone(), &conversion)?
        }
        _ if plugged.pin_leaf.is_image() => {
            converted_image(graph, wire, conversion, plugged.pin_leaf, target)?
        }
        _ => convert_with(
            graph,
            wire.producer.clone(),
            DataType::Slot(target.slot_type.clone()),
            conversion,
        )?,
    };
    Ok((converted, warning))
}

/// The types a wire is plugged between, as [`plugged_types`] finds them.
struct PluggedTypes<'a> {
    /// What the wire's producer gives.
    from: SlotType,
    /// What the target declares it takes: one value of it for an input of code, whatever function
    /// its placement applies to it.
    into: SlotType,
    /// The type of the target's pin.
    pin_leaf: &'a LeafType,
    /// Whether what it takes is converted value by value: no column, which plugs only as it is.
    is_converted: bool,
}

/// The types `wire` is plugged between into `target`; `None` where `slots::plug` has nothing to
/// say of them: a Bundle, a column read row by row or plugged as it is - but for a Brick passed
/// as a function, which plugs as `plug` passes it.
fn plugged_types<'a>(wire: &Wire, target: &'a Target) -> Option<PluggedTypes<'a>> {
    let (Some(from), SlotType::Leaf(pin_leaf)) =
        (wire.producer.pin_type().slot_type(), target.slot_type)
    else {
        return None;
    };
    let declared_by_code = (target.contract)
        .and_then(InputSlotContract::leaf)
        .filter(|leaf| leaf.carrier == Carrier::Code)
        .map(|leaf| SlotType::Leaf(leaf.slot_type.clone()));
    let into = declared_by_code.unwrap_or_else(|| target.slot_type.clone());
    let into_form = into.as_leaf()?.form();
    let is_converted = ConvertedInto::of(into_form).is_some();
    let is_passed_as_function =
        wire.passed_as_function.is_some() && matches!(into_form, Form::Function { .. });
    (is_converted || is_passed_as_function).then_some(PluggedTypes {
        from,
        into,
        pin_leaf,
        is_converted,
    })
}

/// `wire`'s image converted per pixel as `conversion` says, into the
/// encoding `target` accepts first for its ValueType, or else a float one, so the
/// encoding pass has nothing left to convert.
fn converted_image(
    graph: &mut HirGraph,
    wire: &Wire,
    conversion: ResolvedConversion,
    to_leaf: &LeafType,
    target: &Target,
) -> Result<OutputPin<TypedAtConstruction>> {
    let listed = target
        .accepts
        .as_ref()
        .and_then(|accepts| accepts.listed(to_leaf.value_type()))
        .and_then(|listed| listed.first().copied());
    let encoding = match listed {
        Some(encoding) => encoding,
        None => image_working_encoding(to_leaf)?,
    };
    convert_image_with(
        graph,
        wire.producer.clone(),
        conversion,
        to_leaf.clone(),
        encoding,
    )
}

/// The Bundle at `path`, composed from its members: each from the wire into
/// it, else from the rest - the wire into `path` itself, else `rest`, what
/// the Bundle holding it takes it from. A value member with neither is
/// plugged with a read of its entry of the value store; any other is an
/// error naming it.
fn compose(
    graph: &mut HirGraph,
    wiring: &NodeWires,
    path: &SlotPath,
    bundle: &Bundle,
    optional: bool,
    rest: Option<OutputPin<TypedAtConstruction>>,
    warnings: &mut Vec<Error>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let rest = wiring
        .wired
        .get(path)
        .map(|wire| wire.producer.clone())
        .or(rest);
    let mut composed = HirBundle::with_optional(bundle.clone(), optional);
    for member in bundle.members() {
        let member_path = path.then(&member.id);
        let wire = wiring.wired.get(&member_path).cloned();
        let rest_of_member = |graph: &mut HirGraph| {
            rest.clone()
                .map(|rest| member_of(graph, rest, member, path))
                .transpose()
        };
        let producer = match &member.slot_type {
            SlotType::Bundle {
                bundle: inner,
                optional: inner_optional,
            } if wiring.composed.contains(&member_path) => {
                // Its own rest, when wired, overrides the outer one.
                let inner_rest = match wire {
                    Some(_) => None,
                    None => rest_of_member(graph)?,
                };
                Some(compose(
                    graph,
                    wiring,
                    &member_path,
                    inner,
                    *inner_optional || optional,
                    inner_rest,
                    warnings,
                )?)
            }
            _ => match wire {
                Some(wire) => {
                    let target = Target {
                        slot_type: &member.slot_type,
                        contract: wiring.interface.input_contract_at(&member_path),
                        accepts: None,
                        reads_function_type: None,
                    };
                    let (converted, warning) =
                        converted_producer(graph, &wire, &target, &member_path)?;
                    warnings.extend(warning);
                    Some(converted)
                }
                None => rest_of_member(graph)?,
            },
        };
        if let Some(producer) = producer {
            composed
                .input_pin(member.id.as_str())?
                .connect(producer)
                .fix(format!(
                    "remove the wire into '{member_path}', or plug in an output of the type it expects"
                ))?;
        }
    }
    // TODO(Slots) the editor sets no value on a member's pin yet: these
    // entries stay at their defaults.
    plug_unwired_value_inputs_with_stored_reads(graph, &mut composed, |member| {
        Ok(wiring.unwired_input_key(path.then(&SlotId::new(member)?)))
    })?;
    // The pins are the members', in order.
    let unwired = bundle
        .members()
        .iter()
        .zip(composed.input_pins())
        .find(|(_, pin)| pin.from().is_none());
    if let Some((member, _)) = unwired {
        return Err(
            user_error!("'{}' is wired to nothing", path.then(&member.id)).fix(format!(
                "wire it, or wire a Bundle holding it into '{path}'"
            )),
        );
    }
    Ok(graph.add_node(composed))
}

/// `member` of what `bundle` produces, found in it as a wire into a Bundle
/// pin finds it: by its role when it has one, else by its id. `path` is the split input the
/// Bundle is the rest of.
fn member_of(
    graph: &mut HirGraph,
    bundle: OutputPin<TypedAtConstruction>,
    member: &Member,
    path: &SlotPath,
) -> Result<OutputPin<TypedAtConstruction>> {
    let only_member = Bundle::new(vec![member.clone()], false)?;
    read_member(graph, bundle, only_member, &member.id).fix(format!(
        "wire into '{path}' a Bundle holding '{}', or wire that member itself",
        member.id
    ))
}

/// The output at `path` of a UiNode whose outputs are `outputs`: one of them,
/// or a member of one, at any depth.
fn output_at(
    graph: &mut HirGraph,
    outputs: &OutputPins,
    path: &SlotPath,
) -> Result<OutputPin<TypedAtConstruction>> {
    let missing = || {
        user_error!("the node it comes from has no output '{path}'")
            .fix("its file no longer declares that output: move the wire to another output, or remove it")
    };
    let mut producer = outputs
        .iter()
        .find(|(name, _)| *name == path.slot.as_str())
        .map(|(_, producer)| producer.clone())
        .ok_or_else(missing)?;
    let has_member = producer
        .pin_type()
        .as_data_slot()
        .is_some_and(|slot_type| slot_type.member_type(&path.member).is_some());
    if !path.member.is_root() && !has_member {
        return Err(missing());
    }
    for id in path.member.ids() {
        let Some(SlotType::Bundle { bundle, .. }) = producer.pin_type().as_data_slot().cloned()
        else {
            return Err(internal_error!(
                "'{path}' is a member of the output, yet '{id}' is read from no Bundle"
            ));
        };
        producer = read_member(graph, producer, bundle, id)?;
    }
    Ok(producer)
}

/// Member `id` of what `producer` makes, read as a member of `bundle` -
/// optional when the producer is.
fn read_member(
    graph: &mut HirGraph,
    producer: OutputPin<TypedAtConstruction>,
    bundle: Bundle,
    id: &SlotId,
) -> Result<OutputPin<TypedAtConstruction>> {
    let optional = producer
        .pin_type()
        .as_data_slot()
        .is_some_and(SlotType::is_optional);
    let mut read = HirBundleMember::with_optional(bundle, id, optional)?;
    read.bundle.connect(producer)?;
    Ok(graph.add_node(read))
}

/// The type of what is wired whole into the input `input`: what it is placed with
/// (`Interface::placement`).
pub(super) fn wired_slot_type(
    wired: &BTreeMap<SlotPath, Wire>,
    input: &SlotId,
) -> Option<SlotType> {
    produced_slot_type(&wired.get(&SlotPath::of_slot(input.clone()))?.producer)
}

/// The Bundles `path` is a member of, at every depth.
fn ancestors(path: &SlotPath) -> Vec<SlotPath> {
    std::iter::successors(path.parent(), SlotPath::parent).collect()
}
