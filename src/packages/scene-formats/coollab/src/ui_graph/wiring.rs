use super::place::SceneLowering;
use super::{UiNode, UiNodeIndex, interface_of};
use crate::ui_node_kind::image_working_storage;
use compiler::hir_graph::HirGraph;
use compiler::image::flat_color_image;
use compiler::ir::{HirBundle, HirBundleMember, HirConstantDyn, ValueFunctionType};
use compiler::pin::{
    InputPinGroup, OutputPin, OutputPins, PinType, TypedAtConstruction, produced_slot_type,
};
use compiler::{
    convert, plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_constants,
    plug_unwired_value_inputs_with_stored_reads,
};
use runtime::operations::prelude::{DataType, DtyColorImage};
use runtime::{NodeId, TableCellsSource, TableId, ValueKey};
use scene_format::SceneId;
use slots::prelude::ColorValue;
use slots::{
    AcceptedEncodings, Bundle, Carrier, Conversion, ConvertedInto, InputSlotContract, Interface,
    LeafType, Member, OutputSlotContract, Passability, PassedAsFunction, Plug, PlugEnd, PlugTo,
    ResolutionSource, SlotId, SlotPath, SlotType, StorageRequirement, Stored, TableRows, plug,
    refusal_error,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use table::{cells_of_rows, named_table_read};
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
/// read from the value store - or for a default function no UiNode owns (a rule's), its default.
pub(super) fn plug_unwired(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    wiring: &NodeWires,
) -> Result<()> {
    plug_unwired_image_inputs_with(graph, node, |graph, _| unwired_image(graph))?;
    plug_unwired_values(graph, node, wiring, &SlotPath::of_slot)
}

/// Plugs the value and Table inputs of `node` left unwired, each the input or member `path` gives
/// for its pin's id, as `wiring` reads values nothing is wired into.
fn plug_unwired_values(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    wiring: &NodeWires,
    path: &dyn Fn(SlotId) -> SlotPath,
) -> Result<()> {
    let tables_set = plug_unwired_tables(graph, node, wiring, path)?;
    match wiring.unwired {
        UnwiredValues::Stored {
            scene,
            node: id,
            declared,
        } => {
            // A value set on an input it has no pin of - a role input of a Brick passed as the
            // function of it - would be dropped. A pin named as no slot is (a call's own
            // `update_rate.rate`) is no input to set.
            let pins: BTreeSet<SlotId> = (node.input_pins().iter())
                .filter_map(|pin| Some(path(SlotId::new(pin.name()).ok()?).slot))
                .collect();
            verify_all_read(declared, |input| pins.contains(input))?;
            plug_unwired_value_inputs_with_stored_reads(graph, node, |pin| {
                let slot = path(SlotId::new(pin)?);
                let declared = match declared.get(&slot.slot) {
                    Some(written) if slot.member.is_root() => Some(
                        (wiring.interface.input(slot.slot.as_str()))
                            .with_internal_context(|| {
                                format!("'{}' is set on no input", slot.slot)
                            })?
                            .value_from_written(written)
                            .with_context(|| format!("in the value set on '{}'", slot.slot))?,
                    ),
                    Some(_) | None => None,
                };
                let key = ValueKey::UnwiredNodeInput {
                    scene,
                    node: id,
                    slot,
                };
                Ok((key, declared))
            })
        }
        // Nothing edits them: no UiNode shows the function (`309-Default Functions.md`).
        UnwiredValues::Defaults { set_inputs } => {
            let values_set = plug_inputs_set(graph, node, wiring.interface, set_inputs, path)?;
            verify_all_read(set_inputs, |input| {
                tables_set.contains(input) || values_set.contains(input)
            })?;
            plug_unwired_value_inputs_with_constants(graph, node)
        }
    }
}

/// A user error where `is_read` says no input reads a value of `set`, by input.
fn verify_all_read(
    set: &BTreeMap<SlotId, serde_json::Value>,
    is_read: impl Fn(&SlotId) -> bool,
) -> Result<()> {
    match set.keys().find(|input| !is_read(input)) {
        Some(unread) => Err(user_error!(
            "'{unread}' is set on no unwired input of a value or a Table"
        )
        .fix("set it on another input, or remove it")),
        None => Ok(()),
    }
}

/// Plugs each input of `node` taking a named Table (`KeyframeTable<T>`) left unwired, the input
/// `path` gives for its pin's id, with a read of the table its UiNode holds of it, which its
/// placement created - or for a default function no UiNode owns (a rule's), the rows its scene
/// declares, or the ones its holder sets: the inputs it read rows set on, declared or set.
fn plug_unwired_tables(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    wiring: &NodeWires,
    path: &dyn Fn(SlotId) -> SlotPath,
) -> Result<BTreeSet<SlotId>> {
    let mut read_set = BTreeSet::new();
    for pin in node.input_pins_mut() {
        if pin.from().is_some() || pin.is_inherited() {
            continue;
        }
        let pin_type = pin.pin_type();
        let Some(named) = (pin_type.as_data()).and_then(|data| match data {
            DataType::Slot(slot_type) => slot_type.named_table(),
            _ => None,
        }) else {
            continue;
        };
        let slot = path(SlotId::new(pin.name())?);
        let source = match wiring.unwired {
            UnwiredValues::Stored {
                scene,
                node,
                declared,
            } => {
                // The rows its owner's default sets are the ones the table it holds starts at.
                if declared.contains_key(&slot.slot) {
                    read_set.insert(slot.slot.clone());
                }
                TableCellsSource::Stored {
                    table: TableId::of_unwired_input(scene, node, &slot),
                }
            }
            UnwiredValues::Defaults { set_inputs } => {
                let declared = (wiring.interface.input(slot.slot.as_str()))
                    .and_then(|input| input.default_rows.clone());
                let rows = match set_inputs.get(&slot.slot) {
                    Some(written) => {
                        read_set.insert(slot.slot.clone());
                        TableRows::read(&named, written)
                            .with_context(|| format!("in the rows set on '{}'", slot.slot))?
                    }
                    None => declared.unwrap_or_default(),
                };
                TableCellsSource::Constant(Arc::new(cells_of_rows(&named, &rows)?))
            }
        };
        let mut read = named_table_read(source, &named)?;
        read.label = Some(pin.label().to_owned());
        pin.connect(graph.add_node(read))?;
    }
    Ok(read_set)
}

/// Plugs each value input of `node` its holder `set`s, by the input of `interface` `path` gives
/// for its pin's id, with a constant of what it sets; returns the inputs it plugged.
fn plug_inputs_set(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    interface: &Interface,
    set: &BTreeMap<SlotId, serde_json::Value>,
    path: &dyn Fn(SlotId) -> SlotPath,
) -> Result<BTreeSet<SlotId>> {
    let mut plugged = BTreeSet::new();
    for pin in node.input_pins_mut() {
        if pin.from().is_some() || pin.is_inherited() || pin.default_value().is_none() {
            continue;
        }
        let slot = path(SlotId::new(pin.name())?);
        let Some(written) = (slot.member.is_root())
            .then(|| set.get(&slot.slot))
            .flatten()
        else {
            continue;
        };
        let value = (interface.input(slot.slot.as_str()))
            .with_internal_context(|| format!("'{}' is set on no input", slot.slot))?
            .value_from_written(written)
            .with_context(|| format!("in the value set on '{}'", slot.slot))?;
        let constant = graph.add_node(HirConstantDyn::new(value));
        pin.connect(constant)?;
        plugged.insert(slot.slot);
    }
    Ok(plugged)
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
}

impl Wire {
    /// What a function placed into an input nothing is wired into feeds it, as a wire would: its
    /// output, declared `from_contract`, no conversion chosen.
    pub(super) fn of_default(
        producer: OutputPin<TypedAtConstruction>,
        from_contract: Option<OutputSlotContract>,
    ) -> Self {
        Self {
            producer,
            from_contract,
            conversion: None,
        }
    }
}

impl SceneLowering<'_> {
    /// What each wire into the UiNode at `index` carries, by the input or member it plugs into:
    /// its producer's output - or, from a Brick passed as the function of its role inputs, that
    /// function, where the input `reader` declares takes it (`slots::PassedAsFunction`). `reader`
    /// is the UiNode's interface, `None` for one whose inputs read no function. A user error on a
    /// wire reading a function its Brick cannot be passed as.
    pub(super) fn wires_into(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        reader: Option<&Interface>,
    ) -> Result<BTreeMap<SlotPath, Wire>> {
        self.wires_into_from(graph, index, reader, |_| true)
    }

    /// [`Self::wires_into`], of the wires from the UiNodes `keep_producer` keeps alone.
    pub(super) fn wires_into_from(
        &self,
        graph: &mut HirGraph,
        index: UiNodeIndex,
        reader: Option<&Interface>,
        keep_producer: impl Fn(UiNodeIndex) -> bool,
    ) -> Result<BTreeMap<SlotPath, Wire>> {
        let mut wired = BTreeMap::new();
        let wires = (self.ui_graph.connections.iter()).filter(|wire| wire.to == index);
        for connection in wires.filter(|wire| keep_producer(wire.from)) {
            let reads = reader.and_then(|reader| reader.input_contract_at(&connection.to_input));
            // A scene wired into an input taking it as a function is compiled into its reader's
            // (`BoundSlots::functions`): no data on the wire.
            if reads.is_some_and(|reads| reads.function_signature().is_some()) {
                continue;
            }
            let in_the_wire = || format!("reading the wire into '{}'", connection.to_input);
            let placed = self
                .placed(connection.from)
                .internal_context("it is fed by a node that has not been built yet")?;
            let value = output_at(graph, &placed.outputs, &connection.from_output)
                .with_context(in_the_wire)?;
            let reads_function = match (&placed.passed_as_function, reads) {
                (Some(passed), Some(reads)) if connection.from_output.member.is_root() => {
                    let read = passed.function_read_by(reads).map_err(|refusal| {
                        let from = produced_slot_type(&value).unwrap_or_else(|| reads.slot_type());
                        let input = connection.to_input.to_string();
                        refusal_error(&from, &reads.slot_type(), &input, &refusal)
                    })?;
                    read.is_some()
                }
                _ => false,
            };
            let producer = if reads_function {
                (placed.function.clone())
                    .internal_context("the function a Brick is passed as was not built")?
            } else {
                value
            };
            let from_interface = interface_of(&self.ui_node(connection.from)?.kind, self.scenes)?;
            wired.insert(
                connection.to_input.clone(),
                Wire {
                    producer,
                    from_contract: from_interface
                        .output_contract_at(&connection.from_output)
                        .cloned(),
                    conversion: connection.conversion.clone(),
                },
            );
        }
        Ok(wired)
    }

    /// Whether a wire out of the UiNode at `index`, a Brick `passed` as a function, reads that
    /// function ([`Self::wires_into`]): what it is built for.
    pub(super) fn is_read_as_function(
        &self,
        index: UiNodeIndex,
        passed: &PassedAsFunction,
    ) -> bool {
        if self.previewed == Some(index) && is_shown_by_the_root(passed) {
            return true;
        }
        (self.ui_graph.connections.iter())
            .filter(|connection| {
                connection.from == index && connection.from_output.member.is_root()
            })
            .any(|connection| {
                let Ok(reader) = self.ui_node(connection.to) else {
                    return false;
                };
                let Ok(interface) = interface_of(&reader.kind, self.scenes) else {
                    return false;
                };
                (interface.input_contract_at(&connection.to_input))
                    .is_some_and(|reads| matches!(passed.function_read_by(reads), Ok(Some(_))))
            })
    }
}

/// Whether the root shows the function `passed` would be passed as: plotted, or as a ramp. One of
/// a value no working encoding holds (a text) is shown neither way.
fn is_shown_by_the_root(passed: &PassedAsFunction) -> bool {
    let Passability::Passable(function) = &passed.passability else {
        return false;
    };
    (function.as_leaf())
        .and_then(|leaf| ValueFunctionType::in_working_encoding(leaf).ok())
        .is_some_and(|function| compiler::is_shown_as_a_plot_or_ramp(&function))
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
    let size_inputs = wiring.interface.image_size_inputs();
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
        // Where a function wired into it is baked at, if the wire chose.
        let mut resolution = None;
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
                        pin_type: pin_type.clone().internal_context("an input with no pin")?,
                        contract: wiring.interface.input_contract_at(&input),
                        accepts: (node.input_pin_view(input.slot.as_str()).ok())
                            .and_then(|pin| pin.root_accepts().cloned()),
                        size_inputs: &size_inputs,
                    };
                    let (converted, chosen, warning) =
                        converted_producer(graph, wire, &target, &input)?;
                    warnings.extend(warning);
                    resolution = chosen;
                    Some(converted)
                }
                None => None,
            },
        };
        if let Some(producer) = producer {
            let mut pin = node.input_pin(input.slot.as_str())?;
            if let Some(resolution) = resolution {
                pin.bake_at(resolution)?;
            }
            pin.connect(producer).fix(format!(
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
    /// What the values of its inputs and members left unwired read.
    unwired: UnwiredValues<'a>,
    /// Its scene's: what each input and member declares of the values it
    /// takes.
    interface: &'a Interface,
    wired: &'a BTreeMap<SlotPath, Wire>,
    composed: BTreeSet<SlotPath>,
}

/// What an input or member of a value reads while nothing is wired into it.
#[derive(Clone, Copy)]
enum UnwiredValues<'a> {
    /// What the app edits: the entry of the value store the authored scene `scene` keys by its
    /// UiNode `node`, or for a Table, the table the UiNode holds of it. Starts at what `declared`
    /// sets, by input ([`UiNode::values_set_by_owner`]).
    Stored {
        scene: SceneId,
        node: NodeId,
        declared: &'a BTreeMap<SlotId, serde_json::Value>,
    },
    /// Its default, a constant, or what its holder sets on it, by input
    /// (`slots::DefaultFunction::inputs`): a default function no UiNode owns (a rule's).
    Defaults {
        set_inputs: &'a BTreeMap<SlotId, serde_json::Value>,
    },
}

impl<'a> NodeWires<'a> {
    /// What `wired` wires into `ui_node`, of the scene `lowering` lowers, placing a scene of
    /// `interface`: a wire into a member composes every Bundle above it, split or not.
    pub(super) fn new(
        lowering: &SceneLowering,
        ui_node: &'a UiNode,
        interface: &'a Interface,
        wired: &'a BTreeMap<SlotPath, Wire>,
    ) -> Self {
        let composed = (ui_node.split_inputs.iter().cloned())
            .chain(wired.keys().flat_map(ancestors))
            .collect();
        Self {
            unwired: UnwiredValues::Stored {
                scene: lowering.ui_graph.scene,
                node: ui_node.id,
                declared: &ui_node.values_set_by_owner,
            },
            interface,
            wired,
            composed,
        }
    }

    /// What `wired` wires into a default function of `interface`, its values left unwired at
    /// their defaults, or what its holder `set`s.
    pub(super) fn of_default_function(
        interface: &'a Interface,
        wired: &'a BTreeMap<SlotPath, Wire>,
        set: &'a BTreeMap<SlotId, serde_json::Value>,
    ) -> Self {
        Self {
            unwired: UnwiredValues::Defaults { set_inputs: set },
            interface,
            wired,
            composed: wired.keys().flat_map(ancestors).collect(),
        }
    }
}

/// The input or member a wire plugs into, as its conversion needs it.
pub(super) struct Target<'a> {
    /// The type of its pin: data, or the function its code calls what is wired into it as.
    pub(super) pin_type: PinType,
    /// What its scene declares of it, when found: its domain, its options,
    /// how it loses alpha.
    pub(super) contract: Option<&'a InputSlotContract>,
    /// What it accepts, for an image: the encoding a conversion makes.
    pub(super) accepts: Option<AcceptedEncodings>,
    /// The inputs of an image's size of its scene, which a function baked for it may take its
    /// resolution from (`Interface::image_size_inputs`).
    pub(super) size_inputs: &'a [SlotId],
}

/// `wire`'s producer as `target`, at `path`, reads it: through the
/// conversion `slots::plug` offers, as the wire chose it, or each part's
/// default where it chose nothing or what it chose is no longer offered,
/// which is a warning. One the compiler inserts by itself - a subtype's -
/// is left to `insert_conversions`, as everywhere; the others are `compiler::convert`'s. An input
/// of code is plugged as it declares, one value of it, whatever function its placement applies
/// to it. A user error, naming its quick fixes, on a wire `plug` refuses. Also where the wire
/// chose a function it carries to be baked at, which the target's pin is to take
/// (`InputPinView::bake_at`).
pub(super) fn converted_producer(
    graph: &mut HirGraph,
    wire: &Wire,
    target: &Target,
    path: &SlotPath,
) -> Result<(
    OutputPin<TypedAtConstruction>,
    Option<ResolutionSource>,
    Option<Error>,
)> {
    let unchanged = Ok((wire.producer.clone(), None, None));
    let Some(plugged) = plugged_types(wire, target) else {
        return unchanged;
    };
    let from = PlugEnd::of_output(&plugged.from, wire.from_contract.as_ref());
    let to = PlugTo::of_input(&plugged.into, target.contract, target.size_inputs);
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
    let applied = offer.applied(wire.conversion.as_ref());
    let warning = applied.fell_back().then(|| {
        user_error!("the conversion chosen on the wire into '{path}' no longer fits its types, and is back to its default")
            .fix("choose it again on the wire")
    });
    let choice = applied.conversion();
    let resolution = choice.resolution.clone();
    if offer.is_implicit(choice) {
        return Ok((wire.producer.clone(), resolution, warning));
    }
    let conversion = offer.resolved(choice)?;
    let converted = convert(
        graph,
        wire.producer.clone(),
        &target.pin_type,
        conversion,
        |leaf| image_target_storage(leaf, target),
    )?;
    Ok((converted, resolution, warning))
}

/// The types a wire is plugged between, as [`plugged_types`] finds them.
struct PluggedTypes {
    /// What the wire's producer gives.
    from: SlotType,
    /// What the target declares it takes: one value of it for an input of code, whatever function
    /// its placement applies to it.
    into: SlotType,
}

/// The types `wire` is plugged between into `target`; `None` where `slots::plug` has nothing to
/// say of them: a Bundle, a column read row by row or plugged as it is.
fn plugged_types(wire: &Wire, target: &Target) -> Option<PluggedTypes> {
    let (Some(from), Some(pin_type)) = (
        wire.producer.pin_type().slot_type(),
        target.pin_type.slot_type(),
    ) else {
        return None;
    };
    let pin_leaf = pin_type.as_leaf()?;
    let declared_by_code = (target.contract).and_then(|contract| {
        let leaf = contract
            .leaf()
            .filter(|leaf| leaf.carrier == Carrier::Code)?;
        // A generic input declares its parameter's unbound ValueType, its pin the bound one (a
        // Mix's `T` a colour).
        let declared = match &contract.generic {
            // TODO(Bricks) lower against the interface read for the placement's binding, which
            // declares the bound type itself, instead of borrowing the pin's.
            Some(_) => pin_leaf.clone(),
            None => leaf.slot_type.clone(),
        };
        Some(SlotType::Leaf(
            declared.in_form(leaf.slot_type.form().clone()),
        ))
    });
    let into = declared_by_code.unwrap_or(pin_type);
    // Converted value by value: no column, which plugs only as it is.
    ConvertedInto::of(into.as_leaf()?.form())
        .is_some()
        .then_some(PluggedTypes { from, into })
}

/// How an image converted into `target`, of `leaf`, is stored: in the encoding `target` converts
/// an image known only at runtime to (`AcceptedEncodings::best_target`), in a format it
/// requires (`Stored::conversion_target`), or else as images are worked on, so the encoding pass
/// has nothing left to convert.
fn image_target_storage(leaf: &LeafType, target: &Target) -> Result<Stored> {
    let best = (target.accepts.as_ref())
        .and_then(|accepts| accepts.listed(leaf.value_type()))
        .and_then(|listed| AcceptedEncodings::best_target(&listed, None));
    let formats = (target.contract)
        .and_then(InputSlotContract::leaf)
        .and_then(|leaf| StorageRequirement::formats_of(leaf.storage.as_ref()));
    match best {
        Some(encoding) => Stored::conversion_target(encoding, None, formats),
        None => image_working_storage(leaf),
    }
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
                        pin_type: DataType::Slot(member.slot_type.clone()).into(),
                        contract: wiring.interface.input_contract_at(&member_path),
                        accepts: None,
                        // Only a pin's root takes a chosen resolution (`InputPinView::bake_at`).
                        size_inputs: &[],
                    };
                    let (converted, _, warning) =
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
    plug_unwired_values(graph, &mut composed, wiring, &|member| path.then(&member))?;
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
