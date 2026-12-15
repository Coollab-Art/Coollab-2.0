//! The node graph as a scene: placed in another graph like any scene, it
//! takes what its Input UiNodes declare and gives what its Output UiNodes
//! do, and is built by lowering its UiGraph (`ui_graph::build_scene_graph`).
//! See `266-Graph Scenes.md`.

use crate::ui_graph::{
    GraphIndex, InputDefault, UiConnection, UiGraph, UiNodeIndex, at_node, build_scene_graph,
    interface_of, node_at, upstream_of,
};
use crate::ui_node_kind::graph_ui_node_pin_id;
use crate::{OutputDeclaration, PlacedAs, ShownValueType, UiNodeKind};
use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::ir::ValueFunctionType;
use scene_format::{Placed, SceneFormat, Scenes, is_stored_at_a_resolution_scale};
use slots::{
    ArgumentUse, Arriving, Carrier, CodeEncoding, Dimension, Form, Genericity, InheritedRole,
    InputSlot, InputSlotContract, Interface, LeafType, NotAnArgument, OutputSlot,
    OutputSlotContract, SlotId, SlotPath, SlotType, ValueType, add_inherited_role,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use tasks::TaskContext;
use utils::{Error, Result, ResultExt, unsupported_error};

/// A graph scene, and the scenes its UiNodes run, as they were when it was
/// derived: whoever derives it derives it again when one of those changes.
/// Not a file: a graph lives in its project's document.
#[derive(Debug, Clone)]
pub struct GraphScene {
    graph: UiGraph,
    scenes: Scenes,
    /// Its interface, read once: what its graph is built against.
    interface: Result<Interface>,
}

impl GraphScene {
    /// `graph`, whose UiNodes run scenes of `scenes`.
    pub fn new(graph: UiGraph, scenes: Scenes) -> Self {
        let interface = graph_interface(&graph, &scenes);
        Self {
            graph,
            scenes,
            interface,
        }
    }
}

impl SceneFormat for GraphScene {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((self.interface.clone()?, Vec::new()))
    }

    async fn build_graph(
        &self,
        _: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let interface = self.interface.as_ref().map_err(Error::clone)?;
        build_scene_graph(&self.graph, &self.scenes, interface, bound)
    }
}

/// What a graph whose UiNodes run scenes of `scenes` takes and gives: an
/// input per Input UiNode, an output per Output UiNode, each in
/// [`sort_in_interface_order`]; then an input per inherited role its
/// UiNodes read ([`inherited_roles`]), which its callers fill. An image input takes any colour,
/// placing the function standing in for its role and its type while nothing is wired into it,
/// baked (`InputDeclaration::stand_in_function`): a Transition's From a Checkerboard, its To a
/// Radial Gradient. An image output gives the colour ValueType of what is wired into its Output
/// UiNode ([`shown_value_type`]): a graph showing a PNG gives a `Color`, one showing what its
/// image input received the ValueType it is placed with.
// TODO(Slots) in the order and groups the user authors, in an inputs list of
// the scene's properties (the plan's section K).
pub fn graph_interface(ui_graph: &UiGraph, scenes: &Scenes) -> Result<Interface> {
    let mut inputs = input_slots(ui_graph)?;
    let mut outputs: Vec<OutputSlot> = Vec::new();
    let mut outputs_returning_code = HashSet::new();
    for (index, output) in ui_graph.output_nodes() {
        let slot = match returned_code_type(ui_graph, scenes, index, output) {
            Ok(Some(function)) => {
                outputs_returning_code.insert(index);
                output.returned_function_slot(&function)
            }
            Ok(None) => {
                let shown = shown_value_type(ui_graph, scenes, index, output, &inputs);
                output.interface_slot(shown)
            }
            Err(error) => Err(error),
        };
        let slot = slot.with_context(|| {
            let label = ui_graph
                .nodes
                .get(index.0)
                .map_or(Cow::Borrowed("?"), |node| node.label());
            format!("the node '{label}'")
        })?;
        outputs.push(slot);
    }
    sort_in_interface_order(&mut outputs, |output| {
        (output.label(Dimension::Two), &output.contract.id)
    });
    // What the Outputs are built of, the UiNodes owned by them included.
    let upstream = upstream_of(ui_graph, &outputs_of(ui_graph))?;
    decide_argument_uses(
        ui_graph,
        scenes,
        &upstream,
        &outputs_returning_code,
        &mut inputs,
    )?;
    inputs.extend(
        inherited_roles(ui_graph, scenes, &upstream, &outputs_returning_code)?
            .into_iter()
            .map(InputSlot::of_inherited_role),
    );
    let interface = Interface { inputs, outputs };
    interface
        .verify()
        .fix("delete one of them, and add it again")?;
    Ok(interface)
}

/// The inputs of the scene `ui_graph`, one per Input UiNode, in
/// [`sort_in_interface_order`]: a user error, on its UiNode, on an Input that
/// cannot be one.
pub(crate) fn input_slots(ui_graph: &UiGraph) -> Result<Vec<InputSlot>> {
    let mut inputs: Vec<InputSlot> = Vec::new();
    for node in &ui_graph.nodes {
        if let UiNodeKind::Input(input) = &node.kind {
            let slot = (input
                .interface_slot(node.input_default.as_ref().and_then(InputDefault::value)))
            .map_err(at_node(node))?;
            inputs.push(slot);
        }
    }
    sort_in_interface_order(&mut inputs, |input| {
        (input.label(Dimension::Two), &input.contract.id)
    });
    Ok(inputs)
}

/// Decides whether each of `inputs`, those of `ui_graph`'s Input UiNodes taking a single value,
/// can take the argument of a function its graph is passed as
/// (`InputSlot::argument_use_override`), as [`argument_use_of`] says. `upstream` are what its
/// Outputs are built of: no other UiNode is lowered, whatever it reads.
fn decide_argument_uses(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    upstream: &[UiNodeIndex],
    outputs_returning_code: &HashSet<UiNodeIndex>,
    inputs: &mut [InputSlot],
) -> Result<()> {
    let wires = GraphIndex::of(ui_graph);
    let mut built: HashSet<UiNodeIndex> = upstream.iter().copied().collect();
    for (index, node) in ui_graph.nodes.iter().enumerate() {
        if node.owner.is_some() {
            built.insert(UiNodeIndex(index));
        }
    }
    for (index, node) in ui_graph.nodes.iter().enumerate() {
        let UiNodeKind::Input(input) = &node.kind else {
            continue;
        };
        let Some(slot) = (inputs.iter_mut()).find(|slot| slot.contract.id == input.id) else {
            continue;
        };
        if input.slot_type.single_value_type().is_none() {
            continue;
        }
        slot.argument_use_override = Some(argument_use_of(
            (ui_graph, &wires),
            scenes,
            UiNodeIndex(index),
            &built,
            outputs_returning_code,
        )?);
    }
    Ok(())
}

/// Whether the Input UiNode at `input` can take an argument: it can where every UiNode `built`
/// between it and the Outputs reads it as code, until an Output returning code
/// (`outputs_returning_code`, as [`returned_code_type`] says) - the identity of the argument the
/// lowering gives in its place is then lifted through them (`ui_graph::build_scene_graph`). Else
/// refused, naming the first UiNode reading it as data (a particle system, a bake, an Output
/// returning data), or as reaching no Output. An error where a UiNode reading it does not load.
fn argument_use_of(
    (ui_graph, wires): (&UiGraph, &GraphIndex),
    scenes: &Scenes,
    input: UiNodeIndex,
    built: &HashSet<UiNodeIndex>,
    outputs_returning_code: &HashSet<UiNodeIndex>,
) -> Result<ArgumentUse> {
    let mut reaches_an_output = false;
    let mut to_visit = vec![input];
    let mut visited = HashSet::new();
    while let Some(producer) = to_visit.pop() {
        if !visited.insert(producer) {
            continue;
        }
        for wire in (wires.out_of(producer).iter()).filter(|wire| built.contains(&wire.to)) {
            let reader = node_at(ui_graph, wire.to)?;
            let read_as_data = || {
                ArgumentUse::Refused(NotAnArgument::ReadAsData {
                    by: Some(reader.label().into_owned()),
                })
            };
            if let UiNodeKind::Output(_) = reader.kind {
                if !outputs_returning_code.contains(&wire.to) {
                    return Ok(read_as_data());
                }
                reaches_an_output = true;
                continue;
            }
            if input_carrier_at(ui_graph, scenes, wire)? != Some(Carrier::Code) {
                return Ok(read_as_data());
            }
            to_visit.push(wire.to);
        }
    }
    if !reaches_an_output {
        return Ok(ArgumentUse::Refused(NotAnArgument::Unused));
    }
    Ok(ArgumentUse::Argument)
}

/// What the input `wire` goes into carries what is wired; `None` where it declares nothing of
/// it. An error, on its UiNode, where that UiNode does not load.
fn input_carrier_at(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    wire: &UiConnection,
) -> Result<Option<Carrier>> {
    let reader = node_at(ui_graph, wire.to)?;
    let interface = interface_of(&reader.kind, scenes).map_err(at_node(reader))?;
    Ok((interface.input_contract_at(&wire.to_input)).and_then(InputSlotContract::carrier))
}

/// The colour ValueType of what the image Output UiNode at `index`, declaring
/// `output`, gives, its graph's inputs being `inputs`: that of what is wired
/// into it, as its pin binds it (`OutputDeclaration::shown_value_type`), its
/// graph's image inputs placed with `Color`; or the ValueType of the one image
/// input it follows, when placing that one with `Radiance` makes it
/// `Radiance`. `None` for an output of no image of any colour, and one
/// whose ValueType is not known - nothing wired into it, or a scene upstream that
/// does not load - which keeps its declared ValueType: the graph does not build.
fn shown_value_type<'a>(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    index: UiNodeIndex,
    output: &OutputDeclaration,
    inputs: &'a [InputSlot],
) -> Option<ShownValueType<'a>> {
    let any_colour: Vec<&InputSlotContract> = inputs
        .iter()
        .map(|input| &input.contract)
        .filter(|contract| contract.is_generic())
        .collect();
    let shown_with = |radiance: Option<&SlotId>| {
        let wired = wired_type(ui_graph, scenes, index, &|input: &SlotId| {
            if Some(input) == radiance {
                ValueType::Radiance
            } else {
                ValueType::Color
            }
        })?;
        output.shown_value_type(Some(wired))
    };
    let shown = shown_with(None)?;
    let followed = any_colour
        .into_iter()
        .find(|input| shown_with(Some(&input.id)) != Some(shown));
    Some(match followed {
        Some(input) => ShownValueType::Of(input),
        None => ShownValueType::Fixed(shown),
    })
}

/// The function the Output UiNode at `index`, declaring `output`, returns: what is wired into it
/// where code computes it - a function, or a single value as a Brick computes one - of the single
/// value it declares, or a function of a `Position2D` computing a colour where it declares an
/// image, which its graph returns as code for its caller to compose, in the encoding it is
/// computed in. `None` for anything else wired, and for an image output requiring storage, which
/// bakes what is wired into it ([`returned_image_function`]). An unsupported error for a single
/// value of another colour ValueType, or of an encoding known only as it runs.
pub(crate) fn returned_code_type(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    index: UiNodeIndex,
    output: &OutputDeclaration,
) -> Result<Option<ValueFunctionType>> {
    let Some(declared) = output.slot_type.as_leaf() else {
        return Ok(None);
    };
    if declared.is_function_of_a_position_2d() {
        return returned_image_function(ui_graph, scenes, index);
    }
    if *declared.form() != Form::Value {
        return Ok(None);
    }
    // TODO(Compiler) a generic image input is typed a Color only to type what is wired; the
    // Output's pin typed through `slots::plug` like any input would return any function
    // convertible to the declared type, the conversion composed into the returned code.
    let Some(Predicted {
        slot_type: wired,
        encoding,
        carrier,
        ..
    }) = wired_into_output(ui_graph, scenes, index, &|_| ValueType::Color)
    else {
        return Ok(None);
    };
    let Some(wired) = wired.as_leaf() else {
        return Ok(None);
    };
    let (from, to) = (wired.value_type(), declared.value_type());
    let computes_it = from == to || (from.is_color() && to.is_color());
    if carrier != Carrier::Code || !computes_it {
        return Ok(None);
    }
    let returned = || {
        let wired = SlotType::Leaf(wired.clone());
        format!("returning a {wired} from the output '{}'", output.label)
    };
    // TODO(Compiler) a function of the other colour ValueType converted where it is returned.
    if from != to {
        return Err(unsupported_error!(
            "{}, which returns a {}",
            returned(),
            to.label()
        ));
    }
    // TODO(Color) a colour in a space known only at runtime (a Mix Colors) returned as it is, the
    // captured function carrying the leaf of its space as the domain rule's does.
    let encoding = encoding
        .and_then(|encoding| encoding.fixed())
        .ok_or_else(|| {
            unsupported_error!("{}, whose encoding is known only as it runs", returned())
        })?;
    ValueFunctionType::of_code(wired, encoding).map(Some)
}

/// The function of a `Position2D` computing a colour that the image Output UiNode at `index`
/// returns: what code computes there, unless something requires storing it - its graph at a
/// resolution scale of its own, which stores its images at it, an encoding known only as it runs,
/// or the colour ValueType of a generic image input, known only where its graph is placed - which
/// bakes it (`351-One Conversion Plan.md`).
fn returned_image_function(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    index: UiNodeIndex,
) -> Result<Option<ValueFunctionType>> {
    if !ui_graph.resolution_scale.is_one() {
        return Ok(None);
    }
    let Some(Predicted {
        slot_type: SlotType::Leaf(wired),
        encoding: Some(CodeEncoding::Fixed(encoding)),
        carrier: Carrier::Code,
        follows_an_input: false,
    }) = wired_into_output(ui_graph, scenes, index, &|_| ValueType::Color)
    else {
        // TODO(Compiler) the colour of a generic image input returned as code, its ValueType bound
        // where its graph is placed.
        return Ok(None);
    };
    if !(wired.is_function_of_a_position_2d() && wired.value_type().is_color()) {
        return Ok(None);
    }
    ValueFunctionType::of_code(&wired, encoding).map(Some)
}

/// The type of what is wired whole into the one pin of the Output UiNode at
/// `index`, each UiNode upstream placed as the compile places it
/// (`Interface::binding`), its graph's image inputs of the ValueType
/// `input_value_type` gives. `None` when nothing is wired into it, or a UiNode
/// upstream does not place.
pub(crate) fn wired_type(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    index: UiNodeIndex,
    input_value_type: &dyn Fn(&SlotId) -> ValueType,
) -> Option<SlotType> {
    wired_into_output(ui_graph, scenes, index, input_value_type).map(|wired| wired.slot_type)
}

/// What is wired into an Output UiNode, as its graph's interface predicts it
/// ([`wired_into_output`]).
struct Predicted {
    slot_type: SlotType,
    /// Where it is known before it runs.
    encoding: Option<CodeEncoding>,
    /// What it travels as: code where code computes it, a Brick's single value or function.
    carrier: Carrier,
    /// Whether its ValueType is that of an image input of its graph, generic over colour: known
    /// only where the graph is placed. Passed on by each output its scene binds to the generic
    /// parameter of an input it arrives into.
    follows_an_input: bool,
}

/// The output of a UiNode, as [`wired_into_output`] predicts it: its id, and what it gives.
type PredictedOutput = (SlotId, Predicted);

/// [`wired_type`], the encoding of what is wired where it is known before it runs - as the
/// placement of the UiNode it comes from, solved from what arrives into it, says
/// (`Interface::arriving_encoding`), as the compile solves it; else, for a UiNode running no
/// scene, the one its output declares it produces - and what it travels as, as the output it
/// comes from declares.
fn wired_into_output(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    index: UiNodeIndex,
    input_value_type: &dyn Fn(&SlotId) -> ValueType,
) -> Option<Predicted> {
    type Outputs = HashMap<UiNodeIndex, Vec<PredictedOutput>>;
    let order = upstream_of(ui_graph, &[index]).ok()?;
    let mut outputs: Outputs = HashMap::new();
    let wired_into = |outputs: &Outputs, to: UiNodeIndex, input: &SlotId| {
        let wire = ui_graph.connections.iter().find(|wire| {
            wire.to == to && wire.to_input.member.is_root() && wire.to_input.slot == *input
        })?;
        let (_, wired) = outputs
            .get(&wire.from)?
            .iter()
            .find(|(id, _)| *id == wire.from_output.slot)?;
        let is_root = wire.from_output.member.is_root();
        Some(Predicted {
            slot_type: wired.slot_type.member_type(&wire.from_output.member)?,
            encoding: wired.encoding.filter(|_| is_root),
            carrier: if is_root {
                wired.carrier
            } else {
                Carrier::Data
            },
            follows_an_input: wired.follows_an_input,
        })
    };
    for upstream in order {
        let node = ui_graph.nodes.get(upstream.0)?;
        let types = match &node.kind {
            // No output: nothing is wired from them.
            UiNodeKind::Output(_)
            | UiNodeKind::Placement {
                placed_as: PlacedAs::Rule,
                ..
            }
            | UiNodeKind::TableOfParticles(_) => {
                continue;
            }
            UiNodeKind::Placement { placement, .. } => {
                let interface = interface_of(&node.kind, scenes).ok()?;
                let binding = interface
                    .binding(None, |input| {
                        let wired = wired_into(&outputs, upstream, input)?;
                        Some(Arriving {
                            slot_type: wired.slot_type,
                            encoding: wired.encoding,
                            conversion: None,
                        })
                    })
                    .ok()?;
                let bound_types = &binding.bound_types;
                interface
                    .outputs
                    .iter()
                    .zip(binding.output_types)
                    .filter_map(|(output, slot_type)| {
                        let contract = &output.contract;
                        // A UiNode at a resolution scale of its own stores the images its code
                        // computes (`output_stored_at`).
                        let stored = !placement.quality.resolution_scale.is_one()
                            && (slot_type.as_leaf())
                                .is_some_and(|leaf| is_stored_at_a_resolution_scale(leaf.form()));
                        let carrier = if stored {
                            Carrier::Data
                        } else {
                            contract.carrier().unwrap_or_default()
                        };
                        let follows_an_input = contract.generic.as_ref().is_some_and(|generic| {
                            interface.inputs.iter().any(|input| {
                                matches!(
                                    &input.contract.generic,
                                    Some(Genericity::Parameter(parameter))
                                        if parameter.name == generic.name
                                ) && wired_into(&outputs, upstream, &input.contract.id)
                                    .is_some_and(|wired| wired.follows_an_input)
                            })
                        });
                        let wired = Predicted {
                            slot_type,
                            encoding: (interface.arriving_encoding(contract, bound_types)).ok()?,
                            carrier,
                            follows_an_input,
                        };
                        Some((contract.id.clone(), wired))
                    })
                    .collect()
            }
            // An image's encoding is its caller's, known as it runs.
            UiNodeKind::Input(input) => match input.slot_type.as_leaf() {
                Some(leaf) if leaf.is_function_of_a_position_2d() => {
                    let slot_type = LeafType::new(
                        input_value_type(&input.id),
                        leaf.form().clone(),
                        leaf.wrappers(),
                    )
                    .ok()?;
                    let wired = Predicted {
                        slot_type: SlotType::Leaf(slot_type),
                        encoding: None,
                        carrier: Carrier::Data,
                        follows_an_input: true,
                    };
                    vec![(graph_ui_node_pin_id(), wired)]
                }
                Some(_) | None => own_outputs(&node.kind)?,
            },
            UiNodeKind::InheritedInput(_) | UiNodeKind::Value(_) => own_outputs(&node.kind)?,
        };
        outputs.insert(upstream, types);
    }
    wired_into(&outputs, index, &graph_ui_node_pin_id())
}

/// The outputs of a UiNode of `kind` running no scene, each its type and the encoding it declares
/// it produces ([`declared_encoding`]). `None` for one of no interface of its own.
fn own_outputs(kind: &UiNodeKind) -> Option<Vec<PredictedOutput>> {
    let interface = kind.own_interface()?.ok()?;
    Some(
        (interface.outputs.iter())
            .map(|output| {
                let contract = &output.contract;
                let wired = Predicted {
                    slot_type: contract.slot_type(),
                    encoding: declared_encoding(contract),
                    carrier: contract.carrier().unwrap_or_default(),
                    follows_an_input: false,
                };
                (contract.id.clone(), wired)
            })
            .collect(),
    )
}

/// The encoding `output` declares it produces whole, where it is fixed.
fn declared_encoding(output: &OutputSlotContract) -> Option<CodeEncoding> {
    Some(output.leaf()?.encoding.fixed_encoding()?.into())
}

/// The Output UiNodes of `ui_graph`: what a graph scene's lowering wants.
fn outputs_of(ui_graph: &UiGraph) -> Vec<UiNodeIndex> {
    ui_graph.output_nodes().map(|(index, _)| index).collect()
}

/// Sorts the inputs or the outputs of a graph, each `(label, id)` as
/// `key_of` reads it, as its interface lists them: by label, then by id,
/// since two may share a label.
pub fn sort_in_interface_order<T>(items: &mut [T], key_of: impl Fn(&T) -> (Cow<'_, str>, &SlotId)) {
    items.sort_by(|a, b| key_of(a).cmp(&key_of(b)));
}

/// The inherited roles the lowering of the UiNodes `upstream` of `ui_graph` - the UiNodes wanted
/// and all they depend on ([`upstream_of`]) - reads, sorted by id: those of each - a Time, Date
/// or Render Size Input reading one, a placed scene's role inputs no wire overrides, the
/// render size where an image input of one is plugged transparent, or where a
/// function is wired into data and baked into an image, the
/// parts of the clock a UiNode at a rate of its own steps by
/// (`UpdateRate::clock_roles`). Its graph declares them
/// before lowering any UiNode, in this order, so the parameters its calls
/// pass are the ones its function reads: `build_scene_graph` checks the
/// lowering read no other. A scene that does not load gives none: the
/// graph does not build. `outputs_returning_code` are the Output UiNodes
/// returning what code computes as code ([`returned_code_type`]), baking none.
pub(crate) fn inherited_roles(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    upstream: &[UiNodeIndex],
    outputs_returning_code: &HashSet<UiNodeIndex>,
) -> Result<Vec<InheritedRole>> {
    let mut roles: Vec<InheritedRole> = Vec::new();
    let mut add = |role: InheritedRole| add_inherited_role(&mut roles, role);
    let wired_inputs: HashSet<(UiNodeIndex, &SlotPath)> = ui_graph
        .connections
        .iter()
        .map(|wire| (wire.to, &wire.to_input))
        .collect();
    // A function wired into data is baked (`insert_bakes`), which takes the render size wherever
    // one is, whatever resolution its input requires (`HirGraph::add_node`).
    let is_baked = |wire: &UiConnection| {
        if outputs_returning_code.contains(&wire.to) {
            return false;
        }
        let Some(from) = ui_graph.nodes.get(wire.from.0) else {
            return false;
        };
        let (Ok(from), Ok(carrier_of_input)) = (
            interface_of(&from.kind, scenes),
            input_carrier_at(ui_graph, scenes, wire),
        ) else {
            return false;
        };
        let carrier_of_output =
            (from.output_contract_at(&wire.from_output)).and_then(OutputSlotContract::carrier);
        carrier_of_output == Some(Carrier::Code) && carrier_of_input != Some(Carrier::Code)
    };
    if (ui_graph.connections.iter()).any(|wire| upstream.contains(&wire.to) && is_baked(wire)) {
        add(InheritedRole::render_size());
    }
    for &index in upstream {
        let Some(node) = ui_graph.nodes.get(index.0) else {
            continue;
        };
        if let UiNodeKind::InheritedInput(input) = &node.kind {
            add(input.role.clone());
        }
        let (Some(_), Some(placement)) = (node.kind.scene(), node.placement()) else {
            continue;
        };
        // The placements nested in it read their roles where it is placed.
        for (rank, placed) in placement.placements().into_iter().enumerate() {
            for role in placed.update_rate.clock_roles() {
                add(InheritedRole::Clock(role));
            }
            let Placed::Scene(scene) = placed.placed else {
                continue;
            };
            let Some(interface) = scenes.interface(scene) else {
                continue;
            };
            let is_top = rank == 0;
            for input in &interface.inputs {
                let contract = &input.contract;
                let path = SlotPath::of_slot(contract.id.clone());
                let wired = placed.nested.contains_key(&contract.id)
                    || (is_top && wired_inputs.contains(&(index, &path)));
                if let Some(role) = contract.role.as_ref().and_then(|role| role.inherited()) {
                    if !wired {
                        add(role.clone());
                    }
                    continue;
                }
                if contract.slot_type().is_function_of_a_position_2d() && !wired {
                    add(InheritedRole::render_size());
                }
            }
        }
    }
    roles.sort_by_key(InheritedRole::slot_id);
    Ok(roles)
}
