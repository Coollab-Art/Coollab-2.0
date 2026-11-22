use super::wiring::{
    NodeWires, Target, ancestors, connect_and_plug, converted_producer, wires_into,
};
use super::{
    InputsFrom, UiGraph, UiNode, UiNodeIndex, interface_of, node_at, renderer_table_input,
};
use crate::ui_node_kind::{graph_ui_node_pin_id, image_working_encoding};
use crate::{
    GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration, SceneCall, UiNodeKind, VALUE_INPUT,
    own_ui_node_value_key,
};
use compiler::data_graph::DataGraph;
use compiler::image::flat_color_image;
use compiler::ir::{DtnConstant, DtnForEachRow, DtnStoredReadDyn};
use compiler::pin::{
    IntoOutputPin, OutputPin, OutputPins, TypedAtConstruction, produced_slot_type,
};
use compiler::{BoundFunction, BoundSlots, convert_implicitly};
use runtime::EntryDeclaration;
use runtime::operations::prelude::DataType;
use scene_format::{CallableScenes, SceneId};
use slots::prelude::ColorValue;
use slots::{Accepts, BoundTypes, Interface, Placement, Shape, SlotId, SlotPath};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// One UiNode into the graph, its outputs recorded in `producers`, and its
/// warnings.
pub(super) fn place_ui_node(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    graph: &mut DataGraph,
    producers: &mut HashMap<UiNodeIndex, OutputPins>,
    index: UiNodeIndex,
    inputs: &InputsFrom,
) -> Result<Vec<Error>> {
    let ui_node = node_at(ui_graph, index)?;
    let (outputs, warnings) = match &ui_node.kind {
        UiNodeKind::Scene(scene_call) => place_scene(
            ui_graph, scenes, graph, producers, index, ui_node, scene_call,
        )?,
        UiNodeKind::Input(input) => {
            let producer = match inputs {
                InputsFrom::Parameters(parameters) => parameters
                    .get(&input.id)
                    .cloned()
                    .with_internal_context(|| {
                        format!("the input '{}' has no parameter", input.id)
                    })?,
                InputsFrom::Defaults => input_default(ui_graph, scenes, graph, index, input)?,
            };
            (
                OutputPins::new(vec![(GRAPH_UI_NODE_PIN.to_owned(), producer)]),
                Vec::new(),
            )
        }
        // The graph's parameter playing it: what its caller passes, or for
        // the graph shown on its own, its driver.
        UiNodeKind::InheritedInput(input) => (
            OutputPins::new(vec![(
                GRAPH_UI_NODE_PIN.to_owned(),
                graph.role_parameter(&input.role),
            )]),
            Vec::new(),
        ),
        UiNodeKind::Value(value) => (
            OutputPins::new(vec![(
                GRAPH_UI_NODE_PIN.to_owned(),
                read_own_value_slot(ui_graph, scenes, graph, index, &value.label)?,
            )]),
            Vec::new(),
        ),
        UiNodeKind::Output(output) => {
            place_output(ui_graph, scenes, graph, producers, index, output)?
        }
        // A particle scene lowers them itself (`particles.rs`).
        UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) => {
            return Err(user_error!("it belongs in a particle scene only")
                .fix("delete it, or move it into a particle scene"));
        }
    };
    producers.insert(index, outputs);
    Ok(warnings)
}

/// What the Input UiNode at `index`, declaring `input`, gives with nothing
/// to feed it, its graph shown on its own: an image black, a value the
/// default set on it ([`read_own_value_slot`]).
fn input_default(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    graph: &mut DataGraph,
    index: UiNodeIndex,
    input: &InputDeclaration,
) -> Result<OutputPin<TypedAtConstruction>> {
    if input.slot_type.is_image() {
        let size = graph.render_size();
        return Ok(flat_color_image(graph, size, ColorValue::BLACK).into_output_pin());
    }
    read_own_value_slot(ui_graph, scenes, graph, index, &input.label)
}

/// Adds to `graph` a read of the value set on the input [`VALUE_INPUT`]
/// of the Value or Input UiNode at `index`, labelled `label`: an entry of the
/// value store, which the app writes again whenever it is edited - never a
/// constant, so editing it never recompiles - as an unwired input of any
/// UiNode is read. A user error when a wire goes into it.
fn read_own_value_slot(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    graph: &mut DataGraph,
    index: UiNodeIndex,
    label: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    let ui_node = node_at(ui_graph, index)?;
    let interface = interface_of(&ui_node.kind, scenes)?;
    let slot = interface
        .input(VALUE_INPUT)
        .internal_context("a Value or an Input of a value has an input holding it")?;
    verify_own_value_slot_unwired(ui_graph, index, &interface)?;
    let declaration = EntryDeclaration {
        data_type: DataType::Slot(slot.contract.slot_type()),
        label: label.to_owned(),
        default: slot
            .default
            .clone()
            .internal_context("the input holding a value has a default")?,
    };
    let read = DtnStoredReadDyn::new(
        own_ui_node_value_key(ui_graph.scene, ui_node.id),
        declaration,
    );
    Ok(graph.add_node(read).into_output_pin())
}

/// A user error when a wire goes into an input of the UiNode at `index`, of
/// `interface`, that takes none - its [`VALUE_INPUT`] - as its placement
/// refuses it.
fn verify_own_value_slot_unwired(
    ui_graph: &UiGraph,
    index: UiNodeIndex,
    interface: &Interface,
) -> Result<()> {
    let wired: BTreeSet<&SlotId> = ui_graph
        .connections
        .iter()
        .filter(|wire| wire.to == index)
        .map(|wire| &wire.to_input.slot)
        .collect();
    interface.placement(|id| {
        let contract = &interface.input(id.as_str())?.contract;
        wired.contains(id).then(|| contract.slot_type())
    })?;
    Ok(())
}

/// What the Output UiNode at `index`, declaring `output`, gives: what is
/// wired into it, plugged as a wire into an input of its type is. A user
/// error when nothing is.
fn place_output(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    index: UiNodeIndex,
    output: &OutputDeclaration,
) -> Result<(OutputPins, Vec<Error>)> {
    let wired = wires_into(ui_graph, scenes, graph, producers, index)?;
    let path = SlotPath::of_slot(graph_ui_node_pin_id());
    let Some(wire) = wired.get(&path) else {
        return Err(
            user_error!("nothing is wired into the output '{}'", output.label)
                .fix("wire what the scene gives into it, or delete it"),
        );
    };
    let interface = interface_of(&node_at(ui_graph, index)?.kind, scenes)?;
    let accepts = match output.slot_type.as_simple() {
        Some(simple) if simple.shape() == Shape::Image => {
            Some(Accepts::only(image_working_encoding(simple)?))
        }
        _ => None,
    };
    let target = Target {
        slot_type: &output.slot_type,
        contract: interface.input_contract_at(&path),
        accepts,
    };
    let (mut producer, warning) = converted_producer(graph, wire, &target, &path)?;
    // A value of a subtype plugs as it is, the compiler converting it where
    // an input reads it: none reads a graph's output, so it is converted
    // here, to the type the output declares. An image of a subtype is
    // returned as it is: it carries its encoding.
    let declared = DataType::Slot(output.slot_type.clone());
    if !output.slot_type.is_image() && producer.data_type() != declared {
        producer = convert_implicitly(graph, producer, declared)?;
    }
    Ok((
        OutputPins::new(vec![(GRAPH_UI_NODE_PIN.to_owned(), producer)]),
        warning.into_iter().collect(),
    ))
}

/// The UiNode at `index`, placing `scene_call`, into the graph, its inputs
/// wired or filled in: its outputs, and its scene's interface warnings.
fn place_scene(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    index: UiNodeIndex,
    ui_node: &UiNode,
    scene_call: &SceneCall,
) -> Result<(OutputPins, Vec<Error>)> {
    let scene = scenes.get(scene_call.scene)?;
    // No UiNode name in these errors: `lower` adds it.
    let wired = wires_into(ui_graph, scenes, graph, producers, index)?;
    // Each generic input is bound to the type of what is wired into it
    // whole, an output of a UiNode placed before it, and so already bound.
    let interface = scene.interface()?;
    let placement = interface
        .placement(|input| {
            let wire = wired.get(&SlotPath::of_slot(input.clone()))?;
            produced_slot_type(&wire.producer)
        })
        .map_err(|error| {
            // A renderer draws its particle scene's particles while nothing
            // is wired into it - here, outside one, it draws nothing.
            let draws_nothing = renderer_table_input(interface).is_some_and(|table| {
                !wired.keys().any(|path| path.slot == table.contract.id)
            });
            if draws_nothing {
                error.fix(
                    "to make particles, add a particle scene (the scene bar's + > Particles) and place this node there: it draws that scene's particles",
                )
            } else {
                error
            }
        })?;
    let bound = bound_slots_of(scenes, scene_call, interface, &placement)?;
    let update_rate = ui_node
        .update_rate
        .map(|rate| graph.add_node(DtnConstant::new(rate.clone())));
    let (mut node, mut warnings) = scene.place(&ui_node.instance_label, &bound, update_rate)?;
    node.call_site = Some(ui_node.id);

    // A wire into a member composes every Bundle above it, split or not.
    let composed: BTreeSet<SlotPath> = ui_node
        .split_inputs
        .iter()
        .cloned()
        .chain(wired.keys().flat_map(ancestors))
        .collect();
    let wiring = NodeWires {
        scene: ui_graph.scene,
        node: ui_node.id,
        interface,
        wired: &wired,
        composed: &composed,
    };
    let outputs = if placement.is_per_row() {
        let mut node = DtnForEachRow::new(node, &placement.rows_read)?;
        warnings.extend(connect_and_plug(graph, &mut node, &wiring)?);
        node.add_split(graph)?
    } else {
        warnings.extend(connect_and_plug(graph, &mut node, &wiring)?);
        graph.add_node(node)
    };
    Ok((outputs, warnings))
}

/// What `scene_call`, placing a scene of `interface` as `placement` says,
/// binds it to: its types, and the scene picked for each of its function
/// slots.
pub(super) fn bound_slots_of(
    scenes: &CallableScenes,
    scene_call: &SceneCall,
    interface: &Interface,
    placement: &Placement,
) -> Result<BoundSlots> {
    Ok(BoundSlots {
        functions: picked_functions(scenes, &scene_call.picks, interface, &placement.bound_types)?,
        types: placement.bound_types.clone(),
    })
}

/// The scene `picks` names for each function slot of `interface`, at a
/// placement binding its generic inputs `bound_types`. A user error on a
/// slot with no scene picked, or one gone, or that does not load or fit the
/// slot.
fn picked_functions(
    scenes: &CallableScenes,
    picks: &BTreeMap<SlotId, SceneId>,
    interface: &Interface,
    bound_types: &BoundTypes,
) -> Result<BTreeMap<SlotId, BoundFunction>> {
    let mut functions = BTreeMap::new();
    for slot in &interface.functions {
        let Some(&picked) = picks.get(&slot.id) else {
            return Err(user_error!("no scene is picked for '{}'", slot.label())
                .fix("pick one in its dropdown"));
        };
        let Some(name) = scenes.name(picked) else {
            return Err(
                user_error!("the scene picked for '{}' is gone", slot.label())
                    .fix("pick another one in its dropdown"),
            );
        };
        let picked_as = || format!("'{name}', picked for '{}'", slot.label());
        let scene = scenes.get(picked)?;
        let picked_interface = scene.interface().with_context(picked_as)?;
        slot.constraint
            .verify_fit(picked_interface, bound_types)
            .with_context(|| format!("{} does not fit it", picked_as()))
            .fix("pick another scene in its dropdown")?;
        let callee = scene.callee_for(&BoundSlots::default());
        let function = BoundFunction::new(picked_interface.clone(), callee)?;
        functions.insert(slot.id.clone(), function);
    }
    Ok(functions)
}
