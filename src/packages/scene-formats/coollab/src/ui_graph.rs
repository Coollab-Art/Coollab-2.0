//! The graph the user authored in the UI, in a form no UI framework appears in,
//! and its translation into a `DataGraph` for `compiler` to compile.
//!
//! The editor flattens its own node-graph widget into a [`UiGraph`]; everything
//! from there on - placing each UiNode's scene as a call, wiring pins, deciding
//! what feeds the pins the user left alone - happens here, so it is testable
//! without a UI.
//!
//! A graph is a scene (`GraphScene`): its Input UiNodes are its inputs, each
//! a parameter of the graph it is built into ([`build_scene_graph`]), and
//! its Output UiNodes its outputs, each giving what is wired into it. Shown
//! on its own ([`build_preview_graph`]), nothing feeds its inputs: each
//! gives its default, as a pin left unwired does. Its Time, Date and Render
//! Size Input UiNodes read the graph's inherited inputs, its role
//! parameters; its Value UiNodes an entry of the simulation's value store
//! each, which the app writes, so editing one never recompiles. An input
//! left unwired reads an entry of its own too, keyed by the graph scene,
//! the UiNode and the input (`ValueKey::UnwiredNodeInput`): two placements
//! of one scene keep separate values, and a rename keeps them.
//!
//! A Bundle pin the user split shows its members as pins of their own. A
//! wire from a member of an output reads that member alone (a
//! `DtnBundleMember`, which costs nothing at runtime: codegen picks the
//! member's operand). A split input is composed (a `DtnBundle`) from what is
//! wired into each of its members, the others taken from what is wired into
//! the input whole, its *rest*: wiring a member overrides that member of the
//! rest.
//!
//! A scene with generic inputs is bound, as its UiNode is placed, to the
//! types of what is wired into them (`Interface::bind`): its producers are
//! placed first, so each is already bound, and a chain of UiNodes keeping
//! "the same Table" carries its exact type through. A scene calling a
//! function is bound to the scene the user picked for each of its function
//! slots (`slots::FunctionSlot`), which must fit it, at the types bound.
//!
//! A Table, or one of its columns, wired into an input taking one value
//! applies the UiNode to every row (an implicit map, `DtnForEachRow`): that
//! input reads one row at a time, the inputs wired a single value give it
//! to every row, and each output of the UiNode is a column, one value per
//! row - a wire from it carries the column, which a next UiNode taking one
//! value applies itself to in turn. What is bound and which inputs read rows
//! is the UiNode's `slots::Placement` (`Interface::placement`): the one rule
//! its pins' types follow.
//!
//! A wire plugs as `slots::plug` says: a subtype as it is, the compiler
//! converting it like every subtype (`insert_conversions`), a plug with
//! several readings through the conversion the user chose on the wire
//! (`UiConnection::conversion`), or each part's default, made an explicit
//! conversion DataNode here. A wire `plug` refuses is an error naming the
//! UiNodes that could bridge it.

use crate::ui_node_kind::{graph_ui_node_pin_id, image_working_encoding};
use crate::{
    GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration, SceneCall, UiNodeKind, VALUE_INPUT,
    own_ui_node_value_key,
};
use compiler::data_graph::{DataGraph, DataNode};
use compiler::image::flat_color_image;
use compiler::ir::{DtnBundle, DtnBundleMember, DtnForEachRow, DtnStoredReadDyn};
use compiler::pin::{IntoOutputPin, OutputPin, OutputPins, TypedAtConstruction};
use compiler::{
    BoundFunction, BoundSlots, convert_image_with, convert_implicitly, convert_with,
    plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_stored_reads,
};
use runtime::operations::UpdateRate;
use runtime::operations::prelude::DataType;
use runtime::{EntryDeclaration, NodeId, ValueKey};
use scene_format::{CallableScenes, SceneId};
use slots::prelude::{ColorValue, Value};
use slots::{
    Accepts, BoundConversion, BoundTypes, Bundle, Conversion, EditingSpec, InheritedRole,
    InputSlotContract, Interface, Member, OutputSlotContract, Placement, Plug, PlugEnd, PlugTo,
    Role, Shape, SimpleType, SlotId, SlotPath, SlotType, plug, refusal_error,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// Addresses a UiNode within one [`UiGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodeIndex(pub usize);

/// One UiNode the user placed on the canvas.
#[derive(Debug, Clone)]
pub struct UiNode {
    /// What errors and profiles call it. Display only: two UiNodes may
    /// share one.
    pub instance_label: String,
    /// Which UiNode it is, across every edit: what its scene's state is kept
    /// under, what the values of its inputs left unwired are keyed by, and
    /// what its errors and warnings point at.
    pub id: NodeId,
    pub kind: UiNodeKind,
    /// How often it steps its scene.
    pub update_rate: UpdateRate,
    /// The Bundle inputs, and members of them, the user split into their
    /// members' pins. Each member left unwired takes the rest's, or with no
    /// rest wired is plugged as an unwired input is. One its scene no longer
    /// declares, or no longer as a Bundle, is read as not split.
    pub split_inputs: BTreeSet<SlotPath>,
    /// An Input's: the default set on it, which its graph's interface gives
    /// the UiNodes placing it; `None` for any other, and for an Input
    /// whose type no value sets.
    pub input_default: Option<Value>,
}

/// What a graph scene compiles from: its default left out, which only its
/// graph's interface reads, so setting it compiles nothing again.
impl Hash for UiNode {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        let UiNode {
            instance_label,
            id,
            kind,
            update_rate,
            split_inputs,
            input_default: _,
        } = self;
        (instance_label, id, kind, update_rate, split_inputs).hash(hasher);
    }
}

/// A wire, from an output of a UiNode, or a member of one, to an input of
/// another, or a member of one. `from_output` and `to_input` are the output
/// and the input by `SlotPath`, never by position: an index breaks as soon
/// as the scene gains a pin, silently re-pointing every wire after it
/// (`173-Editor Graph Preview.md`).
#[derive(Debug, Clone, Hash)]
pub struct UiConnection {
    pub from: UiNodeIndex,
    pub from_output: SlotPath,
    pub to: UiNodeIndex,
    pub to_input: SlotPath,
    /// The conversion the user chose on it (`slots::plug`'s, its choices
    /// made); `None` for each part's default. One no longer offered - the
    /// types changed - falls back to the default, with a warning.
    pub conversion: Option<Conversion>,
}

#[derive(Debug, Clone, Hash)]
pub struct UiGraph {
    /// The graph scene it is: what keys the values of its UiNodes' inputs
    /// left unwired, with each UiNode's id.
    pub scene: SceneId,
    pub nodes: Vec<UiNode>,
    pub connections: Vec<UiConnection>,
}

impl UiGraph {
    /// How the values of its Inputs and Values are edited, which its hash
    /// leaves out (`InputDeclaration`'s `Hash`): what to hash besides for
    /// what reads them, a graph scene's interface.
    pub fn editing_specs(&self) -> impl Iterator<Item = &EditingSpec> {
        self.nodes.iter().filter_map(|node| match &node.kind {
            UiNodeKind::Input(input) => Some(&input.editing_spec),
            UiNodeKind::Value(value) => Some(&value.editing_spec),
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Output(_) => None,
        })
    }

    /// The defaults set on its Inputs, which its hash leaves out
    /// ([`UiNode`]'s `Hash`): what to hash besides for its interface.
    pub fn input_defaults(&self) -> impl Iterator<Item = &Value> {
        self.nodes
            .iter()
            .filter_map(|node| node.input_default.as_ref())
    }

    /// Its Output UiNodes, and what each declares.
    pub fn output_nodes(&self) -> impl Iterator<Item = (UiNodeIndex, &OutputDeclaration)> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| Some((UiNodeIndex(index), node.kind.as_output()?)))
    }
}

/// Where a graph's Input UiNodes take what they give from.
enum InputsFrom {
    /// The graph's parameters, by input id: a graph placed in another.
    Parameters(BTreeMap<SlotId, OutputPin<TypedAtConstruction>>),
    /// Their defaults: a graph shown on its own.
    Defaults,
}

/// What lowering some UiNodes built: the graph, the outputs of each UiNode
/// built, and the warnings of the UiNodes' scenes and wires.
struct Lowered {
    graph: DataGraph,
    producers: HashMap<UiNodeIndex, OutputPins>,
    warnings: Vec<Error>,
}

/// The `DataGraph` of `ui_graph` as a scene of `interface` (its
/// `graph_interface`), compiled for `bound`: a parameter per input of
/// `interface`, in order, read by its Input UiNode; an output per output, what is wired into its Output
/// UiNode. UiNodes no output depends on are ignored rather than compiled and
/// discarded. A user error for a graph with no Output UiNode, or one with
/// nothing wired into it.
///
/// Each UiNode calls its scene, which compiles with the graph, the first time
/// a compile reaches it, and once for every compile against the same
/// `scenes`. Input pins the user left unwired are filled in here: image pins
/// with black, value pins with a read of their entry of the value store,
/// which the user can then drive.
/// Also what each UiNode's scene loaded differently from what it asked for.
/// Every error and warning of a UiNode, here or in the compile, carries the
/// UiNode's `NodeId`, for a UI to point at it.
pub fn build_scene_graph(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    interface: &Interface,
    bound: &BoundSlots,
) -> Result<(DataGraph, Vec<Error>)> {
    let mut graph = DataGraph::new();
    // Its inherited roles too, before any UiNode is lowered, in the
    // interface's order: what a call passes them by.
    let (parameters, _) = graph.declare_parameters(&interface.inputs, &bound.types)?;
    let parameters = interface
        .positional_inputs()
        .map(|input| input.contract.id.clone())
        .zip(parameters)
        .collect();
    let outputs: BTreeMap<&SlotId, UiNodeIndex> = ui_graph
        .output_nodes()
        .map(|(index, output)| (&output.id, index))
        .collect();
    if outputs.is_empty() {
        return Err(user_error!("the scene has no Output node")
            .fix("add an Output node, and wire what the scene makes into it"));
    }
    let wanted: Vec<UiNodeIndex> = outputs.values().copied().collect();
    let mut lowered = lower(
        ui_graph,
        scenes,
        &wanted,
        graph,
        &InputsFrom::Parameters(parameters),
    )?;
    for output in &interface.outputs {
        let index = outputs.get(&output.contract.id).with_internal_context(|| {
            format!("no Output node declares '{}'", output.contract.id)
        })?;
        let producer = lowered
            .producers
            .get(index)
            .internal_context("an Output node was not built")?
            .output_pin()?;
        lowered
            .graph
            .add_output(output.contract.id.as_str(), producer);
    }
    verify_reads_only_declared_roles(&lowered.graph, interface)?;
    Ok((lowered.graph, lowered.warnings))
}

/// Errs, as our bug, when lowering a graph scene read an inherited role its
/// `interface` does not list (`graph_interface`'s prediction missed it): the
/// calls placing it would pass one argument fewer than its function takes.
fn verify_reads_only_declared_roles(graph: &DataGraph, interface: &Interface) -> Result<()> {
    let declared: Vec<&InheritedRole> = interface
        .inputs
        .iter()
        .filter_map(|input| input.contract.role.as_ref().and_then(Role::inherited))
        .collect();
    if let Some(role) = graph
        .role_parameters()
        .into_iter()
        .find(|role| !declared.contains(role))
    {
        return Err(internal_error!(
            "the scene reads the inherited input '{}', which its interface does not declare",
            role.slot_id()
        ));
    }
    Ok(())
}

/// The `DataGraph` showing what the UiNode `previewed` of `ui_graph` gives,
/// its Input UiNodes at their defaults: the graph shown on its own. Only
/// what `previewed` depends on is built. As [`build_scene_graph`] otherwise.
pub fn build_preview_graph(
    ui_graph: &UiGraph,
    previewed: UiNodeIndex,
    scenes: &CallableScenes,
) -> Result<(DataGraph, Vec<Error>)> {
    let mut lowered = lower(
        ui_graph,
        scenes,
        &[previewed],
        DataGraph::new(),
        &InputsFrom::Defaults,
    )?;
    // TODO(Editor) the previewed UiNode's only output is what the graph
    // outputs: a scene of several outputs can be placed, but not previewed.
    let output = lowered
        .producers
        .get(&previewed)
        .internal_context("the previewed node was not built")?
        .output_pin()?;
    lowered.graph.set_output(output);
    Ok((lowered.graph, lowered.warnings))
}

/// The UiNodes `wanted` depend on, built into `graph`, producers first.
fn lower(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    wanted: &[UiNodeIndex],
    mut graph: DataGraph,
    inputs: &InputsFrom,
) -> Result<Lowered> {
    // Dependency-first, so a UiNode's producers already have an address by the
    // time it is added: a `DataGraph` child may only reference earlier children.
    let order = upstream_of(ui_graph, wanted)?;

    let mut producers: HashMap<UiNodeIndex, OutputPins> = HashMap::new();
    let mut warnings = Vec::new();
    for index in order {
        let at_node = |error: Error| match node_at(ui_graph, index) {
            Ok(node) => error
                .context(format!("the node '{}'", node.instance_label))
                .attach(node.id),
            Err(_) => error.context("the node '?'"),
        };
        let node_warnings =
            place_ui_node(ui_graph, scenes, &mut graph, &mut producers, index, inputs)
                .map_err(|error| at_node(error.context("building it")))?;
        warnings.extend(node_warnings.into_iter().map(at_node));
    }
    Ok(Lowered {
        graph,
        producers,
        warnings,
    })
}

/// One UiNode into the graph, its outputs recorded in `producers`, and its
/// warnings.
fn place_ui_node(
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

/// The pins of a UiNode of `kind`: those of the scene it places, or its own.
fn interface_of<'a>(kind: &UiNodeKind, scenes: &'a CallableScenes) -> Result<Cow<'a, Interface>> {
    match kind.scene() {
        Some(scene) => Ok(Cow::Borrowed(scenes.get(scene)?.interface()?.as_ref())),
        None => Ok(Cow::Owned(kind.own_interface().internal_context(
            "a node placing no scene has pins of its own",
        )??)),
    }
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
    let placement = interface.placement(|input| {
        let wire = wired.get(&SlotPath::of_slot(input.clone()))?;
        wire.producer.data_type().as_slot().cloned()
    })?;
    let bound = bound_slots_of(scenes, scene_call, interface, &placement)?;
    let (mut node, mut warnings) =
        scene.place(&ui_node.instance_label, &bound, ui_node.update_rate)?;
    node.placed_by = Some(ui_node.id);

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
fn bound_slots_of(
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

/// Connects the inputs of `node` as `wiring` wires them, then plugs those
/// left unwired, but the roles it reads: `DataGraph::add_node` forwards
/// those. Also the warnings of its wires (a chosen conversion no longer
/// offered).
fn connect_and_plug(
    graph: &mut DataGraph,
    node: &mut dyn DataNode,
    wiring: &NodeWires,
) -> Result<Vec<Error>> {
    let warnings = connect_inputs(graph, node, wiring)?;
    plug_unwired_image_inputs_with(graph, node, |graph, _| {
        let size = graph.render_size();
        flat_color_image(graph, size, ColorValue::BLACK)
    })?;
    plug_unwired_value_inputs_with_stored_reads(graph, node, |pin| {
        Ok(wiring.unwired_input_key(SlotPath::of_slot(SlotId::new(pin)?)))
    })?;
    Ok(warnings)
}

/// What a wire into a UiNode carries: its producer, what the output it
/// comes from declares, and the conversion chosen on it.
#[derive(Debug, Clone)]
struct Wire {
    producer: OutputPin<TypedAtConstruction>,
    from_contract: Option<OutputSlotContract>,
    conversion: Option<Conversion>,
}

/// What each wire into the UiNode at `index` carries, by the input or member
/// it plugs into.
fn wires_into(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    index: UiNodeIndex,
) -> Result<BTreeMap<SlotPath, Wire>> {
    let mut wired = BTreeMap::new();
    for connection in ui_graph.connections.iter().filter(|c| c.to == index) {
        let outputs = producers
            .get(&connection.from)
            .internal_context("it is fed by a node that has not been built yet")?;
        let producer = output_at(graph, outputs, &connection.from_output)
            .with_context(|| format!("reading the wire into '{}'", connection.to_input))?;
        let from_interface = interface_of(&node_at(ui_graph, connection.from)?.kind, scenes)?;
        wired.insert(
            connection.to_input.clone(),
            Wire {
                producer,
                from_contract: from_interface
                    .output_contract_at(&connection.from_output)
                    .cloned(),
                conversion: connection.conversion,
            },
        );
    }
    Ok(wired)
}

/// Connects each input of `node` that `wiring` wires or composes: from its
/// wire, through its conversion, or composed from its members' wires and
/// its rest. Errs on a wire into an input or member its scene no longer
/// declares, or one `slots::plug` refuses; also the warnings of its wires.
fn connect_inputs(
    graph: &mut DataGraph,
    node: &mut dyn DataNode,
    wiring: &NodeWires,
) -> Result<Vec<Error>> {
    let mut warnings = Vec::new();
    let (wired, composed) = (wiring.wired, wiring.composed);
    let slots_to_connect: BTreeSet<SlotPath> = wired
        .keys()
        .chain(composed)
        .map(|path| SlotPath::of_slot(path.slot.clone()))
        .collect();
    for input in slots_to_connect {
        let Some(slot_type) = node
            .input_pin(input.slot.as_str())
            .ok()
            .and_then(|pin| pin.data_type().as_slot().cloned())
        else {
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
struct NodeWires<'a> {
    /// The graph scene and the UiNode: what keys the values of its inputs
    /// and members left unwired.
    scene: SceneId,
    node: NodeId,
    /// Its scene's: what each input and member declares of the values it
    /// takes.
    interface: &'a Interface,
    wired: &'a BTreeMap<SlotPath, Wire>,
    composed: &'a BTreeSet<SlotPath>,
}

impl NodeWires<'_> {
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
struct Target<'a> {
    slot_type: &'a SlotType,
    /// What its scene declares of it, when found: its domain, its options,
    /// how it loses alpha.
    contract: Option<&'a InputSlotContract>,
    /// What it accepts, for an image: the encoding a conversion makes.
    accepts: Option<Accepts>,
}

/// `wire`'s producer as `target`, at `path`, reads it: through the
/// conversion `slots::plug` offers, as the wire chose it, or each part's
/// default where it chose nothing or what it chose is no longer offered,
/// which is a warning. One the compiler inserts by itself - a subtype's -
/// is left to `insert_conversions`, as everywhere. A user error, naming its
/// quick fixes, on a wire `plug` refuses.
fn converted_producer(
    graph: &mut DataGraph,
    wire: &Wire,
    target: &Target,
    path: &SlotPath,
) -> Result<(OutputPin<TypedAtConstruction>, Option<Error>)> {
    let unchanged = Ok((wire.producer.clone(), None));
    let (Some(from_type), SlotType::Simple(to_simple)) = (
        wire.producer.data_type().as_slot().cloned(),
        target.slot_type,
    ) else {
        return unchanged;
    };
    // A column read row by row; or one plugged as it is, which is all
    // `plug` allows of a column.
    if !matches!(to_simple.shape(), Shape::Single | Shape::Image) {
        return unchanged;
    }
    let from = PlugEnd::of_output(&from_type, wire.from_contract.as_ref());
    let to = PlugTo::of_input(target.slot_type, target.contract);
    let offer = match plug(from, to) {
        Plug::Allowed(offer) => offer,
        Plug::Refused(refusal) => {
            return Err(refusal_error(
                &from_type,
                target.slot_type,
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
    if offer.is_implicit(choice) {
        return Ok((wire.producer.clone(), warning));
    }
    let conversion = offer.bound(choice)?;
    let converted = if to_simple.shape() == Shape::Image {
        converted_image(graph, wire, conversion, to_simple, target)?
    } else {
        convert_with(
            graph,
            wire.producer.clone(),
            DataType::Slot(target.slot_type.clone()),
            conversion,
        )?
    };
    Ok((converted, warning))
}

/// `wire`'s image converted per pixel as `conversion` says, into the
/// encoding `target` accepts first for its kind, or else a float one, so the
/// encoding pass has nothing left to convert.
fn converted_image(
    graph: &mut DataGraph,
    wire: &Wire,
    conversion: BoundConversion,
    to_simple: &SimpleType,
    target: &Target,
) -> Result<OutputPin<TypedAtConstruction>> {
    let listed = target
        .accepts
        .as_ref()
        .and_then(|accepts| accepts.listed(to_simple.kind()))
        .and_then(|listed| listed.first().copied());
    let encoding = match listed {
        Some(encoding) => encoding,
        None => image_working_encoding(to_simple)?,
    };
    convert_image_with(
        graph,
        wire.producer.clone(),
        conversion,
        to_simple.clone(),
        encoding,
    )
}

/// The Bundle at `path`, composed from its members: each from the wire into
/// it, else from the rest - the wire into `path` itself, else `rest`, what
/// the Bundle holding it takes it from. A value member with neither is
/// plugged with a read of its entry of the value store; any other is an
/// error naming it.
fn compose(
    graph: &mut DataGraph,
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
    let mut composed = DtnBundle::with_optional(bundle.clone(), optional);
    for member in bundle.members() {
        let member_path = path.then(&member.id);
        let wire = wiring.wired.get(&member_path).cloned();
        let rest_of_member = |graph: &mut DataGraph| {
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
/// pin finds it: by its role, else by its id. `path` is the split input the
/// Bundle is the rest of.
fn member_of(
    graph: &mut DataGraph,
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
    graph: &mut DataGraph,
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
        .data_type()
        .as_slot()
        .is_some_and(|slot_type| slot_type.member_type(&path.member).is_some());
    if !path.member.is_root() && !has_member {
        return Err(missing());
    }
    for id in path.member.ids() {
        let Some(SlotType::Bundle { bundle, .. }) = producer.data_type().as_slot().cloned() else {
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
    graph: &mut DataGraph,
    producer: OutputPin<TypedAtConstruction>,
    bundle: Bundle,
    id: &SlotId,
) -> Result<OutputPin<TypedAtConstruction>> {
    let optional = producer
        .data_type()
        .as_slot()
        .is_some_and(SlotType::is_optional);
    let mut read = DtnBundleMember::with_optional(bundle, id, optional)?;
    read.bundle.connect(producer)?;
    Ok(graph.add_node(read))
}

/// The Bundles `path` is a member of, at every depth.
fn ancestors(path: &SlotPath) -> Vec<SlotPath> {
    std::iter::successors(path.parent(), SlotPath::parent).collect()
}

fn node_at(ui_graph: &UiGraph, index: UiNodeIndex) -> Result<&UiNode> {
    ui_graph
        .nodes
        .get(index.0)
        .with_internal_context(|| format!("no node at index {}", index.0))
}

/// The UiNodes `wanted` depend on, dependency-first (a post-order walk up
/// the wires). Errors on a cycle, which a `DataGraph` cannot express.
pub(crate) fn upstream_of(ui_graph: &UiGraph, wanted: &[UiNodeIndex]) -> Result<Vec<UiNodeIndex>> {
    let (order, cycle_at) = utils::producers_first(wanted.iter().copied(), |index| {
        ui_graph
            .connections
            .iter()
            .filter(|connection| connection.to == index)
            .map(|connection| connection.from)
            .collect()
    });
    if let Some(index) = cycle_at {
        let name = node_at(ui_graph, index).map_or("?", |node| &node.instance_label);
        return Err(
            user_error!("the nodes form a cycle, passing through '{name}'")
                .fix("remove one of the wires in the loop"),
        );
    }
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glsl_utils::NAGA_STACK_SIZE;
    use isf::IsfSource;
    use runtime::operations::Module;
    use scene_format::{CallableScene, SceneHashes};
    use std::path::Path;
    use std::sync::Arc;
    use tasks::{Config, Tasks};

    const GENERATOR: &str = r#"/*
{
  "DESCRIPTION": "generator",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "amount", "TYPE": "float", "DEFAULT": 0.5, "MIN": 0.0, "MAX": 1.0 }
  ]
}
*/
void main() { gl_FragColor = vec4(amount, 0.0, 0.0, 1.0); }
"#;

    const POST_PROCESS: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

    /// Feeds itself back through a `PERSISTENT` buffer and reads `TIME`: two
    /// placements share its function, and each keeps its own state, under
    /// its own call path.
    const TRAIL: &str = r#"/*
{
  "DESCRIPTION": "trail",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" }
  ],
  "PASSES": [
    { "TARGET": "trail", "PERSISTENT": true },
    {}
  ]
}
*/
void main() {
    vec4 previous = IMG_THIS_PIXEL(trail);
    vec4 current = IMG_THIS_PIXEL(inputImage) * (0.5 + 0.5 * sin(TIME));
    gl_FragColor = PASSINDEX == 0 ? max(previous * 0.9, current) : previous;
}
"#;

    /// Parses, but its code does not compile.
    const BROKEN: &str = r#"/*
{ "DESCRIPTION": "broken", "CATEGORIES": [], "INPUTS": [] }
*/
void main() { gl_FragColor = not_declared_anywhere; }
"#;

    /// Its first pass reads the buffer the second writes: it compiles, with
    /// a warning.
    const READS_EARLY: &str = r#"/*
{
  "DESCRIPTION": "reads early",
  "CATEGORIES": [],
  "INPUTS": [],
  "PASSES": [{ "TARGET": "first" }, { "TARGET": "second" }, {}]
}
*/
void main() {
    if (PASSINDEX == 0) {
        gl_FragColor = IMG_THIS_PIXEL(second);
    } else {
        gl_FragColor = vec4(1.);
    }
}
"#;

    /// The graph scene a test builds, as the graph it places is.
    const GRAPH_ID: SceneId = SceneId::from_raw(0);
    const GENERATOR_ID: SceneId = SceneId::from_raw(1);
    const POST_ID: SceneId = SceneId::from_raw(2);
    const MISSING_ID: SceneId = SceneId::from_raw(3);
    const TRAIL_ID: SceneId = SceneId::from_raw(4);
    const BROKEN_ID: SceneId = SceneId::from_raw(5);
    const READS_EARLY_ID: SceneId = SceneId::from_raw(6);

    /// What a project derives its scenes to, here ISFs.
    fn scenes() -> CallableScenes {
        let mut scenes = CallableScenes::new();
        for (id, name, fragment) in [
            (GENERATOR_ID, "generator.fs", GENERATOR),
            (POST_ID, "post.fs", POST_PROCESS),
            (TRAIL_ID, "trail.fs", TRAIL),
            (BROKEN_ID, "broken.fs", BROKEN),
            (READS_EARLY_ID, "reads_early.fs", READS_EARLY),
        ] {
            let isf = IsfSource::read_beside(Path::new("nowhere"), name, fragment).unwrap();
            scenes.insert_keeping_compiles(CallableScene::from_source(
                id,
                name,
                SceneHashes::of_whole_source(0),
                isf,
            ));
        }
        scenes
    }

    /// A graph, and the UiNode of it shown.
    struct Previewed {
        graph: UiGraph,
        shown: UiNodeIndex,
    }

    /// `previewed` built as the preview shows it.
    fn build_preview(
        previewed: &Previewed,
        scenes: &CallableScenes,
    ) -> Result<(DataGraph, Vec<Error>)> {
        build_preview_graph(&previewed.graph, previewed.shown, scenes)
    }

    fn ui_node(scene: SceneId, instance_label: &str) -> UiNode {
        ui_node_of(UiNodeKind::Scene(SceneCall::new(scene)), instance_label)
    }

    fn ui_node_of(kind: UiNodeKind, instance_label: &str) -> UiNode {
        UiNode {
            input_default: None,
            instance_label: instance_label.into(),
            id: NodeId::new(0, utils::stable_hash(instance_label)),
            kind,
            update_rate: UpdateRate::EveryFrame,
            split_inputs: BTreeSet::new(),
        }
    }

    /// A wire from the only output of the UiNode at `from`, an image, into
    /// the input `input` of the UiNode at `to`.
    fn wire(from: usize, to: usize, input: &str) -> UiConnection {
        connection(from, "image", to, input)
    }

    fn connection(from: usize, output: &str, to: usize, input: &str) -> UiConnection {
        UiConnection {
            from: UiNodeIndex(from),
            from_output: path(output),
            to: UiNodeIndex(to),
            to_input: path(input),
            conversion: None,
        }
    }

    /// `text`, a slot or a member of one: `pair.a`.
    fn path(text: &str) -> SlotPath {
        SlotPath::parse(text).unwrap()
    }

    /// The graph is only worth anything if it reaches an executable module, so
    /// every case goes all the way through the compiler rather than inspecting
    /// the `DataGraph` (whose shape nobody depends on).
    fn compile(previewed: &Previewed) -> Result<()> {
        compile_against(previewed, &scenes())?;
        Ok(())
    }

    fn compile_against(previewed: &Previewed, scenes: &CallableScenes) -> Result<Module> {
        Ok(compile_with_warnings(previewed, scenes)?.0)
    }

    /// Built, then compiled as the app compiles it: in a task, on workers
    /// with the stack naga needs. Also the warnings of the build and of the
    /// compile.
    fn compile_with_warnings(
        previewed: &Previewed,
        scenes: &CallableScenes,
    ) -> Result<(Module, Vec<Error>)> {
        let (graph, warnings) = build_preview(previewed, scenes)?;
        compile_graph(graph, warnings)
    }

    /// `graph` compiled as the app compiles it, `warnings` the build's.
    fn compile_graph(graph: DataGraph, mut warnings: Vec<Error>) -> Result<(Module, Vec<Error>)> {
        let tasks = Tasks::new(Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..Config::default()
        })?;
        let compiled = tasks.run_and_wait("compile", |task| async move {
            compiler::compile_root(Box::new(graph), &task).await
        });
        tasks.shutdown();
        let (module, compile_warnings) = compiled?;
        warnings.extend(compile_warnings);
        Ok((module, warnings))
    }

    #[test]
    fn single_generator_compiles() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(GENERATOR_ID, "generator")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        compile(&previewed).unwrap();
    }

    #[test]
    fn two_placements_of_the_same_scene_compile() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![
                    ui_node(GENERATOR_ID, "generator 1"),
                    ui_node(POST_ID, "post"),
                    ui_node(GENERATOR_ID, "generator 2"),
                ],
                connections: vec![wire(0, 1, "input_image")],
            },
            shown: UiNodeIndex(1),
        };
        // UiNode 2 is not upstream of the previewed one, so it must not even be built.
        compile(&previewed).unwrap();

        let both_upstream = Previewed {
            graph: UiGraph {
                connections: vec![wire(0, 1, "input_image"), wire(2, 1, "input_image")],
                ..previewed.graph
            },
            ..previewed
        };
        compile(&both_upstream).unwrap();
    }

    /// The UiNodes whose unwired inputs `module` reads, by input.
    fn unwired_inputs_read(module: &Module) -> Vec<(NodeId, String)> {
        module
            .stored_reads()
            .unwrap()
            .into_iter()
            .filter_map(|read| match &read.key {
                ValueKey::UnwiredNodeInput { scene, node, slot } => {
                    assert_eq!(*scene, GRAPH_ID);
                    Some((*node, slot.to_string()))
                }
                ValueKey::Shared(_) | ValueKey::BuiltIn(_) => None,
            })
            .collect()
    }

    /// Two placements of one scene keep the values of their unwired inputs
    /// apart, whatever their labels: each is keyed by its UiNode's id (the
    /// collision `Node Identity.md` called a release blocker).
    #[test]
    fn two_placements_sharing_a_label_keep_separate_unwired_values() {
        let first = ui_node(GENERATOR_ID, "same");
        let mut second = ui_node(GENERATOR_ID, "same");
        second.id = NodeId::new(1, 1);
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![first.clone(), ui_node(POST_ID, "post"), second.clone()],
                connections: vec![wire(0, 1, "input_image"), wire(2, 1, "input_image")],
            },
            shown: UiNodeIndex(1),
        };
        let module = compile_against(&previewed, &scenes()).unwrap();
        let mut read = unwired_inputs_read(&module);
        read.sort();
        let mut expected = vec![
            (first.id, "amount".to_owned()),
            (second.id, "amount".to_owned()),
        ];
        expected.sort();
        assert_eq!(read, expected);
    }

    /// A label is display only: renaming a UiNode and compiling again keeps
    /// the entries its unwired inputs read.
    #[test]
    fn a_renamed_ui_node_keeps_the_keys_of_its_unwired_inputs() {
        let read_with_label = |label: &str| {
            let mut generator = ui_node(GENERATOR_ID, "generator");
            generator.instance_label = label.to_owned();
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![generator],
                    connections: vec![],
                },
                shown: UiNodeIndex(0),
            };
            unwired_inputs_read(&compile_against(&previewed, &scenes()).unwrap())
        };
        assert_eq!(read_with_label("before"), read_with_label("after"));
    }

    /// An image pin the user left alone is filled in, so a post-process on its
    /// own is a valid graph rather than a compile error.
    #[test]
    fn unwired_post_process_compiles() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(POST_ID, "post")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        compile(&previewed).unwrap();
    }

    /// Two placements of an ISF with a `PERSISTENT` buffer and `TIME` call
    /// one function, whose builtins it declares once, each call keeping its
    /// own state.
    #[test]
    fn two_placements_of_a_stateful_scene_call_one_function() {
        let scenes = scenes();
        let alone = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(TRAIL_ID, "trail")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        let twice = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(TRAIL_ID, "trail 1"), ui_node(TRAIL_ID, "trail 2")],
                connections: vec![wire(0, 1, "input_image")],
            },
            shown: UiNodeIndex(1),
        };
        let function_count = |previewed| {
            compile_against(previewed, &scenes)
                .unwrap()
                .functions()
                .count()
        };
        // The graph's own, and the ISF's, the same whether it is placed once
        // or twice.
        assert_eq!(function_count(&twice), function_count(&alone));
    }

    /// A scene's states are named after what they are, not after the scene:
    /// renamed, it declares the same ones, and a recompile keeps them.
    #[test]
    fn renaming_a_scene_keeps_its_state_ids() {
        let state_ids = |name: &str| {
            let isf = IsfSource::read_beside(Path::new("nowhere"), name, TRAIL).unwrap();
            let mut scenes = CallableScenes::new();
            scenes.insert_keeping_compiles(CallableScene::from_source(
                TRAIL_ID,
                name,
                SceneHashes::of_whole_source(0),
                isf,
            ));
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![ui_node(TRAIL_ID, "trail")],
                    connections: vec![],
                },
                shown: UiNodeIndex(0),
            };
            let module = compile_against(&previewed, &scenes).unwrap();
            module
                .functions()
                .flat_map(|(_, function)| function.states.keys().copied().collect::<Vec<_>>())
                .collect::<BTreeSet<_>>()
        };
        let before = state_ids("trail.fs");
        assert!(!before.is_empty());
        assert_eq!(state_ids("renamed.fs"), before);
    }

    /// The `CallableScenes` a project hands every build share each scene's
    /// compile: a recompile of the graph compiles none of its scenes again.
    #[test]
    fn a_scene_compiles_once_across_builds() {
        let scenes = scenes();
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(GENERATOR_ID, "generator")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        let module = || {
            let scene = scenes.get(GENERATOR_ID).unwrap();
            scene
                .callee_for(&BoundSlots::default())
                .compiled()
                .unwrap()
                .module
                .clone()
        };
        compile_against(&previewed, &scenes).unwrap();
        let first = module();
        compile_against(&previewed, &scenes.clone()).unwrap();
        let second = module();
        assert!(Arc::ptr_eq(&first, &second));
    }

    /// A scene that does not compile is reported on the UiNode placing it,
    /// though the scenes compile together.
    #[test]
    fn a_scene_that_does_not_compile_points_at_its_node() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(POST_ID, "post"), ui_node(BROKEN_ID, "broken")],
                connections: vec![wire(1, 0, "input_image")],
            },
            shown: UiNodeIndex(0),
        };
        let error = compile_against(&previewed, &scenes()).unwrap_err();
        assert_eq!(error.find::<NodeId>(), Some(&previewed.graph.nodes[1].id));
    }

    /// A scene that compiles degraded warns on the UiNode placing it.
    #[test]
    fn a_scene_s_warning_points_at_its_node() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(READS_EARLY_ID, "reads early")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        let (_, warnings) = compile_with_warnings(&previewed, &scenes()).unwrap();
        let [warning] = warnings.as_slice() else {
            panic!("expected one warning, got {warnings:?}");
        };
        assert_eq!(warning.find::<NodeId>(), Some(&previewed.graph.nodes[0].id));
    }

    #[test]
    fn unknown_scene_is_an_error() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(MISSING_ID, "missing")],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        assert!(compile(&previewed).is_err());
    }

    #[test]
    fn unknown_input_name_is_an_error() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(GENERATOR_ID, "gen"), ui_node(POST_ID, "post")],
                connections: vec![wire(0, 1, "nope")],
            },
            shown: UiNodeIndex(1),
        };
        assert!(compile(&previewed).is_err());
    }

    #[test]
    fn a_cycle_is_an_error() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![ui_node(POST_ID, "a"), ui_node(POST_ID, "b")],
                connections: vec![wire(0, 1, "input_image"), wire(1, 0, "input_image")],
            },
            shown: UiNodeIndex(1),
        };
        assert!(compile(&previewed).is_err());
    }

    #[test]
    fn a_previewed_ui_node_not_in_the_graph_is_an_error() {
        let previewed = Previewed {
            graph: UiGraph {
                scene: GRAPH_ID,
                nodes: vec![],
                connections: vec![],
            },
            shown: UiNodeIndex(0),
        };
        assert!(compile(&previewed).is_err());
    }

    /// Split pins, generic inputs and UiNodes applied to every row: the
    /// scenes here are built in Rust, of numbers, so a test reads which
    /// operand each call argument is.
    mod scenes_of_numbers {
        use super::*;
        use crate::BuiltInSource;
        use compiler::data_graph::DataGraph;
        use compiler::ir::{DtnConstant, DtnParameterDyn};
        use compiler::table::DtnLoadCsv;
        use runtime::operations::prelude::DataType;
        use runtime::operations::prelude::{Function, OpIndex, Operand, Operation};
        use runtime::operations::{OpCall, OpConvert, OpForEachRow, RowArgument};
        use scene_format::SceneFormat;
        use slots::prelude::{IntegerValue, NumberValue, PathValue};
        use slots::{
            Accepts, BoundFit, BundleContract, DomainFit, Encoding, FloatWidth, InputSlot,
            InputSlotContract, IntWidth, Interface, KindStep, NormalizedToNumber, NormalizedWidth,
            OutputSlot, OutputSlotContract, Produces, SimpleType, SlotId, TypeKind, WireReading,
        };
        use tasks::TaskContext;

        /// A scene of numbers, by what it does.
        #[derive(Debug, Clone, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
        enum NumberScene {
            /// Outputs `pair`: the number `a`, 1, and the integer `b`, 2.
            Pair,
            /// Outputs the number `n`, 5.
            Five,
            /// Outputs its number input `x` as `out`.
            TakesNumber,
            /// Outputs its input `pair`, a number `a` and an integer `b`, as
            /// `pair`.
            TakesPair,
            /// Takes `nested`: a `pair` as `TakesPair` takes it, and a number
            /// `c`, which it outputs as `out`.
            TakesNested,
            /// Outputs `rows`, a Table of a number column `x` and an integer
            /// column `n`, loaded from a CSV.
            Rows,
            /// Outputs its number input `x` as `out`, and takes a number
            /// `factor` it reads nothing of.
            TakesNumberAndFactor,
            /// Outputs its input `level`, a Normalized, as `out`.
            TakesLevel,
        }

        const PAIR_ID: SceneId = SceneId::from_raw(10);
        const FIVE_ID: SceneId = SceneId::from_raw(11);
        const TAKES_NUMBER_ID: SceneId = SceneId::from_raw(12);
        const TAKES_PAIR_ID: SceneId = SceneId::from_raw(13);
        const TAKES_NESTED_ID: SceneId = SceneId::from_raw(14);
        const ROWS_ID: SceneId = SceneId::from_raw(15);
        const FIRST_ROWS_ID: SceneId = SceneId::from_raw(16);
        const TAKES_NUMBER_AND_FACTOR_ID: SceneId = SceneId::from_raw(17);
        const ON_EACH_ROW_ID: SceneId = SceneId::from_raw(18);
        const DOUBLE_X_ID: SceneId = SceneId::from_raw(19);
        const DOUBLE_Z_ID: SceneId = SceneId::from_raw(20);
        const TAKES_LEVEL_ID: SceneId = SceneId::from_raw(21);

        impl SceneFormat for NumberScene {
            fn interface(&self) -> Result<(Interface, Vec<Error>)> {
                let interface = match self {
                    NumberScene::Pair => Interface {
                        inputs: Vec::new(),
                        outputs: vec![pair_output()],
                        functions: Vec::new(),
                    },
                    NumberScene::Five => Interface {
                        inputs: Vec::new(),
                        outputs: vec![OutputSlot::new(number_output("n"))],
                        functions: Vec::new(),
                    },
                    NumberScene::TakesNumber => Interface {
                        inputs: vec![InputSlot::new(number_input("x"))],
                        outputs: vec![OutputSlot::new(number_output("out"))],
                        functions: Vec::new(),
                    },
                    NumberScene::TakesNumberAndFactor => Interface {
                        inputs: vec![
                            InputSlot::new(number_input("x")),
                            InputSlot::new(number_input("factor")),
                        ],
                        outputs: vec![OutputSlot::new(number_output("out"))],
                        functions: Vec::new(),
                    },
                    NumberScene::TakesLevel => Interface {
                        inputs: vec![InputSlot::new(InputSlotContract::new(
                            id("level"),
                            SimpleType::single(TypeKind::Normalized),
                            Accepts::List(vec![Encoding::Normalized(NormalizedWidth::F64)]),
                        ))],
                        outputs: vec![OutputSlot::new(OutputSlotContract::new(
                            id("out"),
                            SimpleType::single(TypeKind::Normalized),
                            Produces::AtRuntime,
                        ))],
                        functions: Vec::new(),
                    },
                    NumberScene::TakesPair => Interface {
                        inputs: vec![InputSlot::new(pair_input())],
                        outputs: vec![pair_output()],
                        functions: Vec::new(),
                    },
                    NumberScene::TakesNested => Interface {
                        inputs: vec![InputSlot::new(InputSlotContract::bundle(
                            id("nested"),
                            BundleContract::new(vec![pair_input(), number_input("c")], false)
                                .unwrap(),
                        ))],
                        outputs: vec![OutputSlot::new(number_output("out"))],
                        functions: Vec::new(),
                    },
                    NumberScene::Rows => Interface {
                        inputs: Vec::new(),
                        outputs: vec![OutputSlot::new(OutputSlotContract::bundle(
                            id("rows"),
                            BundleContract::new(
                                vec![
                                    column_output("x", TypeKind::Number),
                                    column_output("n", TypeKind::Integer),
                                ],
                                true,
                            )
                            .unwrap(),
                        ))],
                        functions: Vec::new(),
                    },
                };
                Ok((interface, Vec::new()))
            }

            async fn build_graph(
                &self,
                _: &str,
                _: &BoundSlots,
                _: &TaskContext,
            ) -> Result<(DataGraph, Vec<Error>)> {
                let mut graph = DataGraph::new();
                match self {
                    NumberScene::Pair => {
                        let mut pair = DtnBundle::new(pair_bundle());
                        let a = graph.add_node(DtnConstant::new(NumberValue(1.0)));
                        pair.input_pin("a")?.connect(a)?;
                        let b = graph.add_node(DtnConstant::new(IntegerValue(2)));
                        pair.input_pin("b")?.connect(b)?;
                        let pair = graph.add_node(pair);
                        graph.add_output("pair", pair);
                    }
                    NumberScene::Five => {
                        let five = graph.add_node(DtnConstant::new(NumberValue(5.0)));
                        graph.add_output("n", five);
                    }
                    NumberScene::TakesNumber | NumberScene::TakesNumberAndFactor => {
                        let x = graph.add_node(DtnParameterDyn::new(0, DataType::NUMBER));
                        graph.add_output("out", x);
                    }
                    NumberScene::TakesLevel => {
                        let level = graph.add_node(DtnParameterDyn::new(0, DataType::NORMALIZED));
                        graph.add_output("out", level);
                    }
                    NumberScene::TakesPair => {
                        let pair = graph.add_node(DtnParameterDyn::new(
                            0,
                            DataType::Slot(SlotType::bundle(pair_bundle())),
                        ));
                        graph.add_output("pair", pair);
                    }
                    NumberScene::TakesNested => {
                        let (interface, _) = self.interface()?;
                        let nested = interface.inputs[0].contract.slot_type();
                        let SlotType::Bundle { bundle, .. } = nested.clone() else {
                            unreachable!("a Bundle contract is a Bundle");
                        };
                        let nested =
                            graph.add_node(DtnParameterDyn::new(0, DataType::Slot(nested)));
                        let c = {
                            let mut c = DtnBundleMember::new(bundle, &id("c"))?;
                            c.bundle.connect(nested)?;
                            graph.add_node(c)
                        };
                        graph.add_output("out", c);
                    }
                    NumberScene::Rows => {
                        let (interface, _) = self.interface()?;
                        let table = interface.outputs[0]
                            .contract
                            .slot_type()
                            .as_table()
                            .expect("the rows are a Table");
                        let path = graph.add_node(DtnConstant::new(PathValue::new("rows.csv")));
                        let mut rows = DtnLoadCsv::new(table)?;
                        rows.path.connect(path);
                        let rows = graph.add_node(rows);
                        graph.add_output("rows", rows);
                    }
                }
                Ok((graph, Vec::new()))
            }
        }

        fn id(text: &str) -> SlotId {
            SlotId::new(text).unwrap()
        }

        fn number_input(slot: &str) -> InputSlotContract {
            InputSlotContract::new(
                id(slot),
                SimpleType::single(TypeKind::Number),
                Accepts::List(vec![Encoding::Number(FloatWidth::F64)]),
            )
        }

        /// The input `pair`: a number `a` and an integer `b`.
        fn pair_input() -> InputSlotContract {
            let integer = InputSlotContract::new(
                id("b"),
                SimpleType::single(TypeKind::Integer),
                Accepts::List(vec![Encoding::Integer(IntWidth::I64)]),
            );
            InputSlotContract::bundle(
                id("pair"),
                BundleContract::new(vec![number_input("a"), integer], false).unwrap(),
            )
        }

        fn number_output(slot: &str) -> OutputSlotContract {
            OutputSlotContract::new(
                id(slot),
                SimpleType::single(TypeKind::Number),
                Produces::AtRuntime,
            )
        }

        fn column_output(slot: &str, kind: TypeKind) -> OutputSlotContract {
            OutputSlotContract::new(
                id(slot),
                SimpleType::shaped(kind, slots::Shape::Buffer),
                Produces::AtRuntime,
            )
        }

        fn pair_output() -> OutputSlot {
            let integer = OutputSlotContract::new(
                id("b"),
                SimpleType::single(TypeKind::Integer),
                Produces::AtRuntime,
            );
            OutputSlot::new(OutputSlotContract::bundle(
                id("pair"),
                BundleContract::new(vec![number_output("a"), integer], false).unwrap(),
            ))
        }

        fn pair_bundle() -> Bundle {
            let SlotType::Bundle { bundle, .. } = pair_output().contract.slot_type() else {
                unreachable!("a Bundle contract is a Bundle");
            };
            bundle
        }

        fn number_scenes() -> CallableScenes {
            let mut scenes = CallableScenes::new();
            for (id, name, scene) in [
                (PAIR_ID, "pair", NumberScene::Pair),
                (FIVE_ID, "five", NumberScene::Five),
                (TAKES_NUMBER_ID, "takes number", NumberScene::TakesNumber),
                (TAKES_PAIR_ID, "takes pair", NumberScene::TakesPair),
                (TAKES_NESTED_ID, "takes nested", NumberScene::TakesNested),
                (ROWS_ID, "rows", NumberScene::Rows),
                (
                    TAKES_NUMBER_AND_FACTOR_ID,
                    "takes number and factor",
                    NumberScene::TakesNumberAndFactor,
                ),
                (TAKES_LEVEL_ID, "takes level", NumberScene::TakesLevel),
            ] {
                scenes.insert_keeping_compiles(CallableScene::from_source(
                    id,
                    name,
                    SceneHashes::of_whole_source(0),
                    scene,
                ));
            }
            // Takes any Table, generic, and outputs its first rows: the
            // same Table.
            let first_rows = BuiltInSource {
                id: "table.keep_first_rows".to_owned(),
            };
            scenes.insert_keeping_compiles(CallableScene::from_source(
                FIRST_ROWS_ID,
                "first rows",
                SceneHashes::of_whole_source(0),
                first_rows,
            ));
            // Calls a function picked for it, giving a number, on each row
            // of any Table; and two such functions, of the number `x` and
            // of the number `z`.
            for (id, name, built_in) in [
                (ON_EACH_ROW_ID, "on each row", "test.on_each_row"),
                (DOUBLE_X_ID, "double x", "test.double_x"),
                (DOUBLE_Z_ID, "double z", "test.double_z"),
            ] {
                let source = BuiltInSource {
                    id: built_in.to_owned(),
                };
                scenes.insert_keeping_compiles(CallableScene::from_source(
                    id,
                    name,
                    SceneHashes::of_whole_source(0),
                    source,
                ));
            }
            scenes
        }

        /// Rows of a number `x` and an integer `n` into Call on each row,
        /// `picked` for its function.
        fn rows_on_each_row(picked: Option<SceneId>) -> Previewed {
            let mut on_each_row = SceneCall::new(ON_EACH_ROW_ID);
            on_each_row
                .picks
                .extend(picked.map(|picked| (id("function"), picked)));
            let on_each_row = ui_node_of(UiNodeKind::Scene(on_each_row), "on each row");
            Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![ui_node(ROWS_ID, "rows"), on_each_row],
                    connections: vec![connection(0, "rows", 1, "table")],
                },
                shown: UiNodeIndex(1),
            }
        }

        /// The scene picked for a function slot is called: it compiles with
        /// the graph, whichever fitting scene is picked.
        #[test]
        fn the_scene_picked_for_a_function_slot_is_called() {
            for picked in [DOUBLE_X_ID, TAKES_NUMBER_ID] {
                let scenes = number_scenes();
                compile_against(&rows_on_each_row(Some(picked)), &scenes).unwrap();
                let callee = scenes
                    .get(picked)
                    .unwrap()
                    .callee_for(&BoundSlots::default());
                assert!(callee.compiled().is_ok(), "{picked}");
            }
        }

        /// No scene picked, one gone, or one that does not fit the slot is
        /// the user's to fix, on the UiNode.
        #[test]
        fn a_missing_gone_or_misfit_pick_is_an_error_on_its_ui_node() {
            for picked in [None, Some(MISSING_ID), Some(DOUBLE_Z_ID), Some(PAIR_ID)] {
                let previewed = rows_on_each_row(picked);
                let error = build_preview(&previewed, &number_scenes()).unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::User, "{picked:?}");
                assert_eq!(
                    error.find::<NodeId>(),
                    Some(&previewed.graph.nodes[1].id),
                    "{picked:?}"
                );
            }
        }

        /// Each call of an entry function, by the label of the UiNode placing it.
        type CallsByLabel = BTreeMap<String, (OpIndex, OpCall)>;

        /// `graph` compiled: its entry function, and each call in it, by
        /// the label of the UiNode placing it.
        fn calls(previewed: &Previewed) -> Result<(Arc<Function>, CallsByLabel)> {
            let module = compile_against(previewed, &number_scenes())?;
            let function = module.entry_function().clone();
            let calls = function
                .operations
                .iter()
                .enumerate()
                .filter_map(|(index, operation)| match operation {
                    Operation::Call(call) => {
                        Some((call.label.clone()?, (OpIndex(index), call.clone())))
                    }
                    _ => None,
                })
                .collect();
            Ok((function, calls))
        }

        /// What each argument of `call` reads.
        fn arguments(call: &OpCall) -> Vec<Operand> {
            call.arguments
                .iter()
                .map(|argument| argument.from)
                .collect()
        }

        fn output_of(call: OpIndex, output: usize) -> Operand {
            Operand::Op { op: call, output }
        }

        /// A generic input is bound to the type wired into it, which an
        /// output the same as it gives on: through two UiNodes keeping the
        /// first rows, the Table comes out of the type it went in.
        #[test]
        fn a_generic_input_is_bound_through_a_chain_of_ui_nodes() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node(FIRST_ROWS_ID, "first"),
                        ui_node(FIRST_ROWS_ID, "second"),
                    ],
                    connections: vec![
                        connection(0, "rows", 1, "table"),
                        connection(1, "kept", 2, "table"),
                    ],
                },
                shown: UiNodeIndex(2),
            };
            let scenes = number_scenes();
            let (graph, _) = build_preview(&previewed, &scenes).unwrap();
            let rows_type = scenes.interface(ROWS_ID).unwrap().outputs[0]
                .contract
                .slot_type();
            let [output] = &graph.output_pin_specs()[..] else {
                panic!("the graph has one output");
            };
            assert_eq!(output.data_type, DataType::Slot(rows_type));
            compile_against(&previewed, &scenes).unwrap();
        }

        /// The calls per row of a compiled graph's entry function, in order.
        fn per_row_ops(previewed: &Previewed) -> Result<Vec<OpForEachRow>> {
            let module = compile_against(previewed, &number_scenes())?;
            Ok(module
                .entry_function()
                .operations
                .iter()
                .filter_map(|operation| match operation {
                    Operation::ForEachRow(op) => Some(op.clone()),
                    _ => None,
                })
                .collect())
        }

        /// A Table wired into an input taking one number applies the UiNode
        /// to every row, the input reading the column of its id; its output
        /// is a column, one number per row.
        #[test]
        fn a_table_into_an_input_of_one_value_applies_the_ui_node_to_every_row() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node(TAKES_NUMBER_ID, "takes number"),
                    ],
                    connections: vec![connection(0, "rows", 1, "x")],
                },
                shown: UiNodeIndex(1),
            };
            let (graph, _) = build_preview(&previewed, &number_scenes()).unwrap();
            let [output] = &graph.output_pin_specs()[..] else {
                panic!("the graph has one output");
            };
            assert_eq!(output.data_type, DataType::NUMBER_BUFFER);
            let [per_row] = &per_row_ops(&previewed).unwrap()[..] else {
                panic!("one UiNode is applied to every row");
            };
            assert!(matches!(per_row.arguments[..], [RowArgument::Row { .. }]));
            assert_eq!(per_row.placed_by, Some(previewed.graph.nodes[1].id));
        }

        /// The input wired one value gives it to every row.
        #[test]
        fn an_input_wired_one_value_is_shared_by_every_row() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node(FIVE_ID, "five"),
                        ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes number and factor"),
                    ],
                    connections: vec![
                        connection(0, "rows", 2, "x"),
                        connection(1, "n", 2, "factor"),
                    ],
                },
                shown: UiNodeIndex(2),
            };
            let [per_row] = &per_row_ops(&previewed).unwrap()[..] else {
                panic!("one UiNode is applied to every row");
            };
            assert!(matches!(
                per_row.arguments[..],
                [RowArgument::Row { .. }, RowArgument::Shared(_)]
            ));
        }

        /// An input left unwired on a UiNode applied to every row reads the
        /// entry its pin sets, keyed as when it is not applied per row.
        #[test]
        fn an_unwired_input_of_a_ui_node_applied_per_row_reads_its_pins_entry() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                    ],
                    connections: vec![connection(0, "rows", 1, "x")],
                },
                shown: UiNodeIndex(1),
            };
            let module = compile_against(&previewed, &number_scenes()).unwrap();
            let factor = ValueKey::UnwiredNodeInput {
                scene: GRAPH_ID,
                node: previewed.graph.nodes[1].id,
                slot: path("factor"),
            };
            assert!(
                module
                    .stored_reads()
                    .unwrap()
                    .iter()
                    .any(|read| read.key == factor)
            );
        }

        /// A UiNode applied to every row gives a column, which applies the
        /// next UiNode taking one value to every row in turn.
        #[test]
        fn a_column_out_of_one_ui_node_applied_per_row_feeds_the_next_per_row() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node(TAKES_NUMBER_ID, "first"),
                        ui_node(TAKES_NUMBER_AND_FACTOR_ID, "second"),
                    ],
                    connections: vec![connection(0, "rows", 1, "x"), connection(1, "out", 2, "x")],
                },
                shown: UiNodeIndex(2),
            };
            assert_eq!(per_row_ops(&previewed).unwrap().len(), 2);
        }

        /// A Table with no column for the input is the user's to fix: by
        /// name, or a role; a column of integers does not feed a number.
        #[test]
        fn a_table_with_no_column_for_the_input_is_an_error() {
            for input in ["factor", "x"] {
                let previewed = Previewed {
                    graph: UiGraph {
                        scene: GRAPH_ID,
                        nodes: vec![
                            ui_node(ROWS_ID, "rows"),
                            ui_node(FIRST_ROWS_ID, "first"),
                            ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                        ],
                        connections: vec![
                            connection(0, "rows", 1, "table"),
                            connection(1, "kept.n", 2, input),
                        ],
                    },
                    shown: UiNodeIndex(2),
                };
                let error = build_preview(&previewed, &number_scenes()).unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::User, "{input}");
            }
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                    ],
                    connections: vec![connection(0, "rows", 1, "factor")],
                },
                shown: UiNodeIndex(1),
            };
            let error = build_preview(&previewed, &number_scenes()).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User);
        }

        /// A generic input wired nothing has no type to be bound to.
        #[test]
        fn a_generic_input_wired_nothing_is_an_error() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![ui_node(FIRST_ROWS_ID, "first")],
                    connections: vec![],
                },
                shown: UiNodeIndex(0),
            };
            assert!(build_preview(&previewed, &number_scenes()).is_err());
        }

        /// A wire from the member `a` of a split output reads that member's
        /// output of the call alone.
        #[test]
        fn a_wire_from_an_output_member_reads_that_member_alone() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(PAIR_ID, "pair"),
                        ui_node(TAKES_NUMBER_ID, "takes number"),
                    ],
                    connections: vec![connection(0, "pair.a", 1, "x")],
                },
                shown: UiNodeIndex(1),
            };
            let (_, calls) = calls(&previewed).unwrap();
            let (pair, _) = calls["pair"];
            assert_eq!(arguments(&calls["takes number"].1), [output_of(pair, 0)]);
        }

        /// The conversion op feeding the argument of the call `label`.
        fn conversion_into(previewed: &Previewed, label: &str) -> OpConvert {
            let (function, calls) = calls(previewed).unwrap();
            let Operand::Op { op, .. } = arguments(&calls[label].1)[0] else {
                panic!("the argument is an op's output");
            };
            match &function.operations[op.0] {
                Operation::Convert(convert) => convert.clone(),
                other => panic!("the argument is converted, not {other:?}"),
            }
        }

        /// An integer is a subtype of a number: it plugs without asking, and
        /// the compiled graph widens it explicitly.
        #[test]
        fn an_integer_wired_into_a_number_input_is_widened() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(PAIR_ID, "pair"),
                        ui_node(TAKES_NUMBER_ID, "takes number"),
                    ],
                    connections: vec![connection(0, "pair.b", 1, "x")],
                },
                shown: UiNodeIndex(1),
            };
            let widened = conversion_into(&previewed, "takes number");
            assert_eq!(widened.conversion.reading.kind, Some(KindStep::Subtype));
            assert_eq!(widened.to, DataType::NUMBER);
        }

        fn number_into_level(conversion: Option<Conversion>) -> Previewed {
            let mut wire = connection(0, "n", 1, "level");
            wire.conversion = conversion;
            Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(FIVE_ID, "five"),
                        ui_node(TAKES_LEVEL_ID, "takes level"),
                    ],
                    connections: vec![wire],
                },
                shown: UiNodeIndex(1),
            }
        }

        /// A number into a Normalized can leave [0, 1]: narrowed into one,
        /// clamped by default, wrapped when the wire says so.
        #[test]
        fn a_wire_s_choice_is_the_conversion_inserted() {
            let clamped = conversion_into(&number_into_level(None), "takes level");
            assert_eq!(clamped.conversion.reading.kind, Some(KindStep::Narrowed));
            assert!(matches!(
                clamped.conversion.reading.fit,
                Some(BoundFit::Clamp { .. })
            ));
            let wrap = Conversion {
                domain: Some(DomainFit::Wrap),
                ..Conversion::default()
            };
            let wrapped = conversion_into(&number_into_level(Some(wrap)), "takes level");
            assert!(matches!(
                wrapped.conversion.reading.fit,
                Some(BoundFit::Wrap { .. })
            ));
        }

        /// A choice stored for other types - the wire once came from a
        /// Normalized - is no longer offered: the default replaces it, with a
        /// warning.
        #[test]
        fn a_stale_choice_falls_back_to_the_default_with_a_warning() {
            let remap = Conversion {
                kind: Some(WireReading::NormalizedToNumber(NormalizedToNumber::AsIs)),
                ..Conversion::default()
            };
            let previewed = number_into_level(Some(remap));
            let (_, warnings) = compile_with_warnings(&previewed, &number_scenes()).unwrap();
            assert_eq!(warnings.len(), 1);
            let clamped = conversion_into(&previewed, "takes level");
            assert!(matches!(
                clamped.conversion.reading.fit,
                Some(BoundFit::Clamp { .. })
            ));
        }

        /// An image into a number is no conversion but an operation: refused,
        /// naming the UiNodes that would bridge it.
        #[test]
        fn a_refused_wire_errs_with_its_quick_fixes() {
            let mut scenes = number_scenes();
            let generator =
                IsfSource::read_beside(Path::new("nowhere"), "generator.fs", GENERATOR).unwrap();
            scenes.insert_keeping_compiles(CallableScene::from_source(
                GENERATOR_ID,
                "generator.fs",
                SceneHashes::of_whole_source(0),
                generator,
            ));
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(GENERATOR_ID, "generator"),
                        ui_node(TAKES_NUMBER_ID, "takes number"),
                    ],
                    connections: vec![wire(0, 1, "x")],
                },
                shown: UiNodeIndex(1),
            };
            let Err(error) = build_preview(&previewed, &scenes) else {
                panic!("an image does not plug into a number");
            };
            assert_eq!(error.kind(), utils::ErrorKind::User);
        }

        /// Each member of a split input takes the wire into it, from two
        /// producers.
        #[test]
        fn a_split_input_is_composed_from_the_wires_into_its_members() {
            let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
            takes_pair.split_inputs.insert(path("pair"));
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(FIVE_ID, "five"),
                        ui_node(PAIR_ID, "pair"),
                        takes_pair,
                    ],
                    connections: vec![
                        connection(0, "n", 2, "pair.a"),
                        connection(1, "pair.b", 2, "pair.b"),
                    ],
                },
                shown: UiNodeIndex(2),
            };
            let (_, calls) = calls(&previewed).unwrap();
            let (five, _) = calls["five"];
            let (pair, _) = calls["pair"];
            assert_eq!(
                arguments(&calls["takes pair"].1),
                [output_of(five, 0), output_of(pair, 1)]
            );
        }

        /// The rest supplies the members left unwired; the one wired
        /// overrides the rest's.
        #[test]
        fn the_rest_supplies_the_members_left_unwired() {
            let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
            takes_pair.split_inputs.insert(path("pair"));
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(FIVE_ID, "five"),
                        ui_node(PAIR_ID, "pair"),
                        takes_pair,
                    ],
                    connections: vec![
                        connection(0, "n", 2, "pair.a"),
                        connection(1, "pair", 2, "pair"),
                    ],
                },
                shown: UiNodeIndex(2),
            };
            let (_, calls) = calls(&previewed).unwrap();
            let (five, _) = calls["five"];
            let (pair, _) = calls["pair"];
            assert_eq!(
                arguments(&calls["takes pair"].1),
                [output_of(five, 0), output_of(pair, 1)]
            );
        }

        /// A split input with nothing wired plugs each value member with an
        /// entry of its own.
        #[test]
        fn an_unwired_value_member_is_plugged_with_an_entry_of_its_own() {
            let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
            takes_pair.split_inputs.insert(path("pair"));
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![takes_pair],
                    connections: Vec::new(),
                },
                shown: UiNodeIndex(0),
            };
            let (function, calls) = calls(&previewed).unwrap();
            let arguments = arguments(&calls["takes pair"].1);
            assert!(
                arguments
                    .iter()
                    .all(|argument| matches!(argument, Operand::Stored(_)))
            );
            let slots: Vec<String> = function
                .stored_reads
                .iter()
                .filter_map(|read| match &read.key {
                    ValueKey::UnwiredNodeInput { slot, .. } => Some(slot.to_string()),
                    ValueKey::Shared(_) | ValueKey::BuiltIn(_) => None,
                })
                .collect();
            assert_eq!(slots, ["pair.a", "pair.b"]);
        }

        /// A wire into a member of an input composes it, split or not: the
        /// member left unwired is plugged.
        #[test]
        fn a_wire_into_a_member_composes_its_input() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(FIVE_ID, "five"),
                        ui_node(TAKES_PAIR_ID, "takes pair"),
                    ],
                    connections: vec![connection(0, "n", 1, "pair.a")],
                },
                shown: UiNodeIndex(1),
            };
            let (_, calls) = calls(&previewed).unwrap();
            let (five, _) = calls["five"];
            assert_eq!(arguments(&calls["takes pair"].1)[0], output_of(five, 0));
        }

        /// A member split again is composed alike, at any depth: its own
        /// rest supplies its members left unwired.
        #[test]
        fn a_member_split_again_is_composed_from_its_own_members() {
            let mut takes_nested = ui_node(TAKES_NESTED_ID, "takes nested");
            takes_nested.split_inputs.insert(path("nested"));
            takes_nested.split_inputs.insert(path("nested.pair"));
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(FIVE_ID, "five"),
                        ui_node(PAIR_ID, "pair"),
                        takes_nested,
                    ],
                    connections: vec![
                        connection(0, "n", 2, "nested.pair.a"),
                        connection(1, "pair", 2, "nested.pair"),
                        connection(0, "n", 2, "nested.c"),
                    ],
                },
                shown: UiNodeIndex(2),
            };
            let (_, calls) = calls(&previewed).unwrap();
            let (five, _) = calls["five"];
            let (pair, _) = calls["pair"];
            assert_eq!(
                arguments(&calls["takes nested"].1),
                [output_of(five, 0), output_of(pair, 1), output_of(five, 0)]
            );
        }

        /// A split kept from before the scene lost the input, or made it
        /// simple, splits nothing: the UiNode still compiles.
        #[test]
        fn a_split_of_an_input_the_scene_no_longer_has_is_ignored() {
            let mut takes_number = ui_node(TAKES_NUMBER_ID, "takes number");
            takes_number.split_inputs.insert(path("gone"));
            takes_number.split_inputs.insert(path("x"));
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![takes_number],
                    connections: Vec::new(),
                },
                shown: UiNodeIndex(0),
            };
            calls(&previewed).unwrap();
        }

        /// A wire into a member the input does not have is the user's to
        /// fix, as one into an input the UiNode does not have is.
        #[test]
        fn a_wire_into_a_missing_member_is_an_error() {
            let previewed = Previewed {
                graph: UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node(FIVE_ID, "five"),
                        ui_node(TAKES_PAIR_ID, "takes pair"),
                    ],
                    connections: vec![connection(0, "n", 1, "pair.c")],
                },
                shown: UiNodeIndex(1),
            };
            assert!(calls(&previewed).is_err());
        }

        /// Graphs as scenes: their Input and Output UiNodes are their
        /// interface, and a graph places another.
        mod graph_scenes {
            use super::*;
            use crate::{
                GRAPH_UI_NODE_PIN, GraphScene, InheritedInputDeclaration, InputDeclaration,
                OutputDeclaration, ValueDeclaration, graph_interface,
            };
            use runtime::operations::TickRate;
            use slots::prelude::Value;
            use slots::{BoundTypes, ClockRole, EditingSpec, InheritedRole};

            const CHILD_ID: SceneId = SceneId::from_raw(30);
            const PREDICATE_ID: SceneId = SceneId::from_raw(31);
            const FILTER_ID: SceneId = SceneId::from_raw(32);
            const X_GREATER_THAN_Y_ID: SceneId = SceneId::from_raw(33);

            fn number_input(label: &str, id: &str) -> UiNode {
                let input = InputDeclaration {
                    id: super::id(id),
                    label: label.to_owned(),
                    slot_type: SlotType::single(TypeKind::Number),
                    editing_spec: EditingSpec::default(),
                };
                ui_node_of(UiNodeKind::Input(input), &format!("{label} input"))
            }

            fn output(label: &str, kind: TypeKind) -> UiNode {
                let output = OutputDeclaration {
                    id: super::id(label),
                    label: label.to_owned(),
                    slot_type: SlotType::single(kind),
                };
                ui_node_of(UiNodeKind::Output(output), &format!("{label} output"))
            }

            /// A wire from the one pin of an Input UiNode, or into that of an
            /// Output UiNode.
            fn from_input(from: usize, to: usize, input: &str) -> UiConnection {
                connection(from, GRAPH_UI_NODE_PIN, to, input)
            }

            fn into_output(from: usize, output: &str, to: usize) -> UiConnection {
                connection(from, output, to, GRAPH_UI_NODE_PIN)
            }

            /// Takes a number `x`, which it gives on as `out`, through
            /// Takes number.
            fn child_graph() -> UiGraph {
                UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        number_input("x", "x"),
                        ui_node(TAKES_NUMBER_ID, "takes number"),
                        output("out", TypeKind::Number),
                    ],
                    connections: vec![from_input(0, 1, "x"), into_output(1, "out", 2)],
                }
            }

            fn with_scene(
                mut scenes: CallableScenes,
                id: SceneId,
                graph: UiGraph,
            ) -> CallableScenes {
                let scene = GraphScene::new(graph, scenes.clone());
                scenes.insert_keeping_compiles(CallableScene::from_source(
                    id,
                    "graph scene",
                    SceneHashes::of_whole_source(0),
                    scene,
                ));
                scenes
            }

            /// Its inputs and outputs, each sorted by label, keep their ids
            /// when relabelled: a parent's wires name them by those.
            #[test]
            fn a_graph_declares_its_input_and_output_ui_nodes_sorted_by_label() {
                let mut graph = UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        number_input("speed", "speed"),
                        ui_node(FIVE_ID, "five"),
                        number_input("amount", "amount"),
                        output("out", TypeKind::Number),
                    ],
                    connections: Vec::new(),
                };
                let ids = |graph: &UiGraph| -> Vec<String> {
                    graph_interface(graph, &number_scenes())
                        .unwrap()
                        .inputs
                        .iter()
                        .map(|input| input.contract.id.to_string())
                        .collect()
                };
                assert_eq!(ids(&graph), ["amount", "speed"]);
                let UiNodeKind::Input(speed) = &mut graph.nodes[0].kind else {
                    panic!("the first UiNode is an Input");
                };
                speed.label = "a speed".to_owned();
                assert_eq!(ids(&graph), ["speed", "amount"]);
                let interface = graph_interface(&graph, &number_scenes()).unwrap();
                assert_eq!(interface.inputs[0].label(), "a speed");
                assert_eq!(interface.outputs[0].contract.id.as_str(), "out");
            }

            /// Placed in another graph, the child is called with what is
            /// wired into its input, which its Input UiNode gives on.
            #[test]
            fn a_graph_placed_in_another_compiles_and_its_input_reaches_the_child() {
                let scenes = with_scene(number_scenes(), CHILD_ID, child_graph());
                let parent = Previewed {
                    graph: UiGraph {
                        scene: GRAPH_ID,
                        nodes: vec![ui_node(FIVE_ID, "five"), ui_node(CHILD_ID, "child")],
                        connections: vec![connection(0, "n", 1, "x")],
                    },
                    shown: UiNodeIndex(1),
                };
                let module = compile_against(&parent, &scenes).unwrap();
                let function = module.entry_function();
                let call_labelled = |function: &Function, label: &str| {
                    function
                        .operations
                        .iter()
                        .enumerate()
                        .find_map(|(index, operation)| match operation {
                            Operation::Call(call) if call.label.as_deref() == Some(label) => {
                                Some((OpIndex(index), call.clone()))
                            }
                            _ => None,
                        })
                        .unwrap()
                };
                let (five, _) = call_labelled(function, "five");
                let (_, child) = call_labelled(function, "child");
                assert_eq!(arguments(&child), [output_of(five, 0)]);

                let compiled = scenes
                    .get(CHILD_ID)
                    .unwrap()
                    .callee_for(&BoundSlots::default());
                let child_module = &compiled.compiled().unwrap().module;
                let (_, takes_number) =
                    call_labelled(child_module.entry_function(), "takes number");
                assert_eq!(arguments(&takes_number), [Operand::Parameter(0)]);
            }

            /// Built as a scene, an Output UiNode nothing is wired into is the
            /// user's to fix, on it.
            #[test]
            fn an_output_with_nothing_wired_into_it_is_an_error_on_its_ui_node() {
                let graph = UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![number_input("x", "x"), output("out", TypeKind::Number)],
                    connections: Vec::new(),
                };
                let interface = graph_interface(&graph, &number_scenes()).unwrap();
                let error =
                    build_scene_graph(&graph, &number_scenes(), &interface, &BoundSlots::default())
                        .unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::User);
                assert_eq!(error.find::<NodeId>(), Some(&graph.nodes[1].id));
            }

            fn number_value(label: &str) -> UiNode {
                let value = ValueDeclaration {
                    label: label.to_owned(),
                    slot_type: SlotType::single(TypeKind::Number),
                    editing_spec: EditingSpec::default(),
                };
                ui_node_of(UiNodeKind::Value(value), &format!("{label} value"))
            }

            fn time_input() -> UiNode {
                let input = InheritedInputDeclaration {
                    role: InheritedRole::Clock(ClockRole::CurrentTime),
                };
                ui_node_of(UiNodeKind::InheritedInput(input), "time input")
            }

            /// A Value UiNode is read through the entry of the value store
            /// of its input holding the value, as an unwired input is, at its
            /// type's default until the app writes it: the value is in no
            /// UiNode's kind, so editing it recompiles nothing.
            #[test]
            fn a_value_is_read_through_the_entry_of_its_own_input() {
                let previewed = Previewed {
                    graph: UiGraph {
                        scene: GRAPH_ID,
                        nodes: vec![number_value("speed"), ui_node(TAKES_NUMBER_ID, "takes")],
                        connections: vec![from_input(0, 1, "x")],
                    },
                    shown: UiNodeIndex(1),
                };
                let module = compile_against(&previewed, &number_scenes()).unwrap();
                let key = own_ui_node_value_key(GRAPH_ID, previewed.graph.nodes[0].id);
                assert_eq!(
                    key,
                    ValueKey::UnwiredNodeInput {
                        scene: GRAPH_ID,
                        node: previewed.graph.nodes[0].id,
                        slot: SlotPath::of_slot(crate::value_input_id()),
                    }
                );
                let reads = module.stored_reads().unwrap();
                let read = reads.iter().find(|read| read.key == key).unwrap();
                assert_eq!(read.declaration.default, Value::Number(NumberValue(0.0)));
            }

            /// No wire feeds a Value's value: a document holding one anyway
            /// (a peer's merge, a script) does not build.
            #[test]
            fn a_wire_into_a_value_s_own_input_is_an_error() {
                let previewed = Previewed {
                    graph: UiGraph {
                        scene: GRAPH_ID,
                        nodes: vec![
                            number_value("speed"),
                            number_value("into"),
                            ui_node(TAKES_NUMBER_ID, "takes"),
                        ],
                        connections: vec![
                            connection(0, GRAPH_UI_NODE_PIN, 1, crate::VALUE_INPUT),
                            from_input(1, 2, "x"),
                        ],
                    },
                    shown: UiNodeIndex(2),
                };
                let error = compile_against(&previewed, &number_scenes()).unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::User);
            }

            /// Reads the time the graph is called with, which it gives as
            /// `now`.
            fn clock_graph() -> UiGraph {
                UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![time_input(), output("now", TypeKind::TimePoint)],
                    connections: vec![into_output(0, GRAPH_UI_NODE_PIN, 1)],
                }
            }

            /// A Time Input UiNode adds the time to its graph's inputs,
            /// which a graph placing it forwards from its own caller: the
            /// root reads it from the driver.
            #[test]
            fn a_time_input_reads_the_time_forwarded_from_the_graph_placing_it() {
                let scenes = with_scene(number_scenes(), CHILD_ID, clock_graph());
                let interface = scenes.interface(CHILD_ID).unwrap();
                let current_time = InheritedRole::Clock(ClockRole::CurrentTime);
                assert!(interface.inputs.iter().any(|input| {
                    input.contract.role == Some(slots::Role::Inherited(current_time.clone()))
                }));

                let parent = Previewed {
                    graph: UiGraph {
                        scene: GRAPH_ID,
                        nodes: vec![ui_node(CHILD_ID, "child")],
                        connections: Vec::new(),
                    },
                    shown: UiNodeIndex(0),
                };
                let module = compile_against(&parent, &scenes).unwrap();
                let parameters = &module.entry_function().parameters;
                assert!(parameters.values().any(|parameter| {
                    parameter.role == Some(slots::Role::Inherited(current_time.clone()))
                }));
            }

            /// The inherited inputs a graph declares are those its lowering
            /// reads, whatever reads them - a Time Input, a placed scene's
            /// role input or its image input left unwired, a UiNode at a
            /// fixed rate - and only for what its Output depends on.
            #[test]
            fn a_graph_declares_each_inherited_input_its_lowering_reads() {
                let image_output = || {
                    let output = OutputDeclaration {
                        id: super::id("image"),
                        label: "image".to_owned(),
                        slot_type: SlotType::IMAGE,
                    };
                    ui_node_of(UiNodeKind::Output(output), "image output")
                };
                let at_fixed_rate = || {
                    let mut node = ui_node(GENERATOR_ID, "generator");
                    node.update_rate = UpdateRate::Fixed(TickRate::at(10.0).unwrap());
                    node
                };
                let time = InheritedRole::Clock(ClockRole::CurrentTime);
                let cases = [
                    (
                        "a Time Input",
                        vec![time_input(), output("now", TypeKind::TimePoint)],
                        vec![into_output(0, GRAPH_UI_NODE_PIN, 1)],
                        vec![time.clone()],
                    ),
                    (
                        "a scene reading the time, its image input unwired",
                        vec![ui_node(TRAIL_ID, "trail"), image_output()],
                        vec![into_output(0, "image", 1)],
                        vec![time.clone(), InheritedRole::render_size()],
                    ),
                    (
                        "a scene at a fixed rate",
                        vec![at_fixed_rate(), image_output()],
                        vec![into_output(0, "image", 1)],
                        vec![
                            time.clone(),
                            InheritedRole::Clock(ClockRole::TimeJump),
                            InheritedRole::render_size(),
                        ],
                    ),
                    (
                        "a Time Input no Output depends on",
                        vec![
                            time_input(),
                            ui_node(GENERATOR_ID, "generator"),
                            image_output(),
                        ],
                        vec![into_output(1, "image", 2)],
                        vec![InheritedRole::render_size()],
                    ),
                ];
                for (case, nodes, connections, mut expected) in cases {
                    let graph = UiGraph {
                        scene: GRAPH_ID,
                        nodes,
                        connections,
                    };
                    let interface = graph_interface(&graph, &scenes()).unwrap();
                    let mut declared: Vec<InheritedRole> = interface
                        .inputs
                        .iter()
                        .filter_map(|input| input.contract.role.as_ref()?.inherited().cloned())
                        .collect();
                    declared.sort_by_key(InheritedRole::slot_id);
                    expected.sort_by_key(InheritedRole::slot_id);
                    assert_eq!(declared, expected, "{case}");
                    build_scene_graph(&graph, &scenes(), &interface, &BoundSlots::default())
                        .unwrap_or_else(|error| panic!("{case}: {error}"));
                }
            }

            /// A role the lowering reads that the interface leaves out would
            /// make each call pass one argument too few: our bug, said so.
            #[test]
            fn a_role_read_but_not_declared_is_an_internal_error() {
                let mut graph = DataGraph::new();
                graph.role_parameter(&InheritedRole::CurrentDate);
                let interface = Interface {
                    inputs: Vec::new(),
                    outputs: Vec::new(),
                    functions: Vec::new(),
                };
                let error = verify_reads_only_declared_roles(&graph, &interface).unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::Internal);
            }

            /// A wire into the pin of an inherited input overrides it: the
            /// graph placing the scene no longer inherits it.
            #[test]
            fn a_wired_inherited_input_is_not_forwarded() {
                let scenes = with_scene(number_scenes(), CHILD_ID, clock_graph());
                let now = ValueDeclaration {
                    label: "now".to_owned(),
                    slot_type: SlotType::single(TypeKind::TimePoint),
                    editing_spec: EditingSpec::default(),
                };
                let current_time = InheritedRole::Clock(ClockRole::CurrentTime);
                let parent = UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        ui_node_of(UiNodeKind::Value(now), "now"),
                        ui_node(CHILD_ID, "child"),
                    ],
                    connections: vec![from_input(0, 1, current_time.slot_id().as_str())],
                };
                let interface = graph_interface(&parent, &scenes).unwrap();
                assert!(interface.inputs.is_empty());
                compile_against(
                    &Previewed {
                        graph: parent,
                        shown: UiNodeIndex(1),
                    },
                    &scenes,
                )
                .unwrap();
            }

            /// Whether a row's `x` is greater than itself: a predicate a
            /// Filter of a Table holding a number `x` picks.
            fn predicate_graph() -> UiGraph {
                UiGraph {
                    scene: GRAPH_ID,
                    nodes: vec![
                        number_input("x", "x"),
                        ui_node(X_GREATER_THAN_Y_ID, "x greater than y"),
                        output("keep", TypeKind::Bool),
                    ],
                    connections: vec![
                        from_input(0, 1, "x"),
                        from_input(0, 1, "y"),
                        into_output(1, "passes", 2),
                    ],
                }
            }

            /// A graph of number inputs giving a Bool fits a Filter's
            /// predicate, and the Filter calls it on each row.
            #[test]
            fn a_graph_giving_a_bool_is_a_filters_predicate() {
                let mut scenes = number_scenes();
                for (id, built_in) in [
                    (FILTER_ID, "table.filter"),
                    (X_GREATER_THAN_Y_ID, "test.x_greater_than_y"),
                ] {
                    let source = crate::BuiltInSource {
                        id: built_in.to_owned(),
                    };
                    scenes.insert_keeping_compiles(CallableScene::from_source(
                        id,
                        built_in,
                        SceneHashes::of_whole_source(0),
                        source,
                    ));
                }
                let scenes = with_scene(scenes, PREDICATE_ID, predicate_graph());

                let predicate = scenes.interface(PREDICATE_ID).unwrap();
                let filter = scenes.interface(FILTER_ID).unwrap();
                let rows = scenes.interface(ROWS_ID).unwrap().outputs[0]
                    .contract
                    .slot_type();
                let bound = BoundTypes::binding(id("table"), rows);
                filter.functions[0]
                    .constraint
                    .verify_fit(predicate, &bound)
                    .unwrap();

                let mut filter_node = SceneCall::new(FILTER_ID);
                filter_node.picks.insert(id("predicate"), PREDICATE_ID);
                let filtered = Previewed {
                    graph: UiGraph {
                        scene: GRAPH_ID,
                        nodes: vec![
                            ui_node(ROWS_ID, "rows"),
                            ui_node_of(UiNodeKind::Scene(filter_node), "filter"),
                        ],
                        connections: vec![connection(0, "rows", 1, "table")],
                    },
                    shown: UiNodeIndex(1),
                };
                compile_against(&filtered, &scenes).unwrap();
            }
        }
    }
}
