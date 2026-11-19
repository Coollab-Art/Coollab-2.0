//! The graph the user authored in the UI, in a form no UI framework appears in,
//! and its translation into a `DataGraph` for `compiler` to compile.
//!
//! The editor flattens its own node-graph widget into a [`UiGraph`]; everything
//! from there on - placing each UiNode's scene as a call, wiring pins, deciding
//! what feeds the pins the user left alone - happens here, so it is testable
//! without a UI.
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
//! value applies itself to in turn. Which inputs read rows is
//! [`reads_rows`], which the editor asks to mark the wire.

use compiler::data_graph::{DataGraph, DataNode, DynOutputNode};
use compiler::image::flat_color_image;
use compiler::ir::{DtnBundle, DtnBundleMember, DtnCall, DtnForEachRow};
use compiler::pin::{OutputPin, OutputPins, TypedAtConstruction};
use compiler::{
    BoundFunction, BoundSlots, plug_unwired_image_inputs_with,
    plug_unwired_value_inputs_with_variables,
};
use runtime::operations::{AuthoredId, UpdateRate};
use scene_format::{CallableScenes, SceneId};
use slots::prelude::ColorValue;
use slots::{BoundTypes, Bundle, Interface, Member, Role, SlotId, SlotPath, SlotType};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// Addresses a UiNode within one [`UiGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodeIndex(pub usize);

/// One scene the user placed on the canvas.
#[derive(Debug, Clone)]
pub struct UiNode {
    /// Distinguishes two placements of the same scene. It becomes the
    /// variable-ID scope of the pins left unwired, so two UiNodes sharing one
    /// produce colliding variable IDs - see `Node Identity.md`.
    pub instance_label: String,
    /// Which UiNode it is, across every edit: what its scene's state is kept
    /// under.
    pub authored_id: AuthoredId,
    /// The scene it places.
    pub scene: SceneId,
    /// How often it steps its scene.
    pub update_rate: UpdateRate,
    /// The Bundle inputs, and members of them, the user split into their
    /// members' pins. Each member left unwired takes the rest's, or with no
    /// rest wired is plugged as an unwired input is. One its scene no longer
    /// declares, or no longer as a Bundle, is read as not split.
    pub split_inputs: BTreeSet<SlotPath>,
    /// The scene picked for each of its scene's function slots, which it
    /// calls. One its scene no longer declares is ignored.
    pub picks: BTreeMap<SlotId, SceneId>,
}

/// A wire, from an output of a UiNode, or a member of one, to an input of
/// another, or a member of one. `from_output` and `to_input` are the output
/// and the input by `SlotPath`, never by position: an index breaks as soon
/// as the scene gains a pin, silently re-pointing every wire after it
/// (`173-Editor Graph Preview.md`).
#[derive(Debug, Clone)]
pub struct UiConnection {
    pub from: UiNodeIndex,
    pub from_output: SlotPath,
    pub to: UiNodeIndex,
    pub to_input: SlotPath,
}

#[derive(Debug, Clone)]
pub struct UiGraph {
    pub nodes: Vec<UiNode>,
    pub connections: Vec<UiConnection>,
    /// What the graph produces. Only the UiNodes upstream of it are compiled.
    pub root: UiNodeIndex,
}

/// Build the `DataGraph` for the sub-graph feeding `ui_graph.root`. UiNodes the
/// root does not depend on are ignored rather than compiled and discarded.
///
/// Each UiNode calls its scene, which compiles with the graph, the first time
/// a compile reaches it, and once for every compile against the same
/// `scenes`. Input pins the user left unwired are filled in here: image pins
/// with black, value pins with a blackboard variable the user can then drive.
/// Also what each UiNode's scene loaded differently from what it asked for.
/// Every error and warning of a UiNode, here or in the compile, carries the
/// UiNode's `AuthoredId`, for a UI to point at it.
pub fn build_data_graph(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
) -> Result<(DataGraph, Vec<Error>)> {
    // Dependency-first, so a UiNode's producers already have an address by the
    // time it is added: a `DataGraph` child may only reference earlier children.
    let order = upstream_of_root(ui_graph)?;

    let mut graph = DataGraph::new();
    let mut producers: HashMap<UiNodeIndex, OutputPins> = HashMap::new();
    let mut warnings = Vec::new();
    for index in order {
        let at_node = |error: Error| match node_at(ui_graph, index) {
            Ok(node) => error
                .context(format!("the node '{}'", node.instance_label))
                .attach(node.authored_id),
            Err(_) => error.context("the node '?'"),
        };
        let node_warnings = add_node(ui_graph, scenes, &mut graph, &mut producers, index)
            .map_err(|error| at_node(error.context("building it")))?;
        warnings.extend(node_warnings.into_iter().map(at_node));
    }

    // TODO(Editor) the root's only output is what the graph outputs: a scene
    // of several outputs can be placed, but not previewed.
    let root = producers
        .get(&ui_graph.root)
        .internal_context("the graph has no output node")?
        .output_pin()?;
    graph.set_output(root);
    Ok((graph, warnings))
}

/// One UiNode into the graph, its inputs wired or filled in, and its scene's
/// interface warnings.
fn add_node(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    graph: &mut DataGraph,
    producers: &mut HashMap<UiNodeIndex, OutputPins>,
    index: UiNodeIndex,
) -> Result<Vec<Error>> {
    let ui_node = node_at(ui_graph, index)?;
    let scene = scenes.get(ui_node.scene)?;
    // No UiNode name in these errors: `build_data_graph` adds it.
    let wired = wired_producers(ui_graph, graph, producers, index)?;
    // Each generic input is bound to the type of what is wired into it
    // whole, an output of a UiNode placed before it, and so already bound.
    let interface = scene.interface()?;
    let bound_types = interface.bind(|input| {
        let producer = wired.get(&SlotPath::of_slot(input.clone()))?;
        producer.data_type().as_slot().cloned()
    })?;
    let bound = BoundSlots {
        functions: picked_functions(scenes, &ui_node.picks, interface, &bound_types)?,
        types: bound_types,
    };
    let (mut node, warnings) = scene.place(&ui_node.instance_label, &bound, ui_node.update_rate)?;
    node.placed_by = Some(ui_node.authored_id);

    // A wire into a member composes every Bundle above it, split or not.
    let composed: BTreeSet<SlotPath> = ui_node
        .split_inputs
        .iter()
        .cloned()
        .chain(wired.keys().flat_map(ancestors))
        .collect();
    let wiring = Wiring {
        scope: &ui_node.instance_label,
        wired: &wired,
        composed: &composed,
    };
    let per_row = inputs_reading_rows(&node, &wired)?;
    let outputs = if per_row.is_empty() {
        connect_and_plug(graph, &mut node, &wiring)?;
        graph.add_node(node)
    } else {
        let mut node = DtnForEachRow::new(node, &per_row)?;
        connect_and_plug(graph, &mut node, &wiring)?;
        let Some(SlotType::Bundle { bundle, .. }) = node.data_type().as_slot().cloned() else {
            return Err(internal_error!(
                "a UiNode applied to every row gives no Table"
            ));
        };
        let table = graph.add_node(node);
        // Each output its column.
        let columns = bundle
            .members()
            .iter()
            .map(|member| {
                let column = read_member(graph, table.clone(), bundle.clone(), &member.id)?;
                Ok((member.id.to_string(), column))
            })
            .collect::<Result<_>>()?;
        OutputPins::new(columns)
    };
    producers.insert(index, outputs);
    Ok(warnings)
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
        let callee = scene.callee(&BoundSlots::default());
        let function = BoundFunction::new(picked_interface.clone(), callee)?;
        functions.insert(slot.id.clone(), function);
    }
    Ok(functions)
}

/// The inputs of `call` that read rows of the Table, or column, `wired`
/// into them (an implicit map), each with the type wired into it.
fn inputs_reading_rows(
    call: &DtnCall,
    wired: &BTreeMap<SlotPath, OutputPin<TypedAtConstruction>>,
) -> Result<BTreeMap<String, SlotType>> {
    let mut per_row = BTreeMap::new();
    for (path, producer) in wired {
        let Some(wired_type) = producer.data_type().as_slot().cloned() else {
            continue;
        };
        if path.member.is_root()
            && DtnForEachRow::row_source(call, path.slot.as_str(), &wired_type)?.is_some()
        {
            per_row.insert(path.slot.to_string(), wired_type);
        }
    }
    Ok(per_row)
}

/// Whether a wire carrying `wired` into the input `input` of a UiNode,
/// which takes `input_type` and plays `role`, applies the UiNode to every
/// row: what the editor marks on the wire. A wire that cannot be read at
/// all is not, the compile says why.
pub fn reads_rows(
    wired: &SlotType,
    input: &SlotId,
    input_type: &SlotType,
    role: Option<&Role>,
) -> bool {
    wired
        .row_source_for(&Member {
            id: input.clone(),
            slot_type: input_type.clone(),
            role: role.cloned(),
        })
        .is_ok_and(|source| source.is_some())
}

/// Connects the inputs of `node` as `wiring` wires them, then plugs those
/// left unwired. The roles it reads, `add_node` forwards to the graph's
/// caller: the driver, at the root.
fn connect_and_plug(graph: &mut DataGraph, node: &mut dyn DataNode, wiring: &Wiring) -> Result<()> {
    connect_inputs(graph, node, wiring)?;
    plug_unwired_image_inputs_with(graph, node, |graph, _| {
        let size = graph.render_size();
        flat_color_image(graph, size, ColorValue::BLACK)
    })?;
    plug_unwired_value_inputs_with_variables(graph, node)
}

/// What each wire into the UiNode at `index` carries, by the input or member
/// it plugs into.
fn wired_producers(
    ui_graph: &UiGraph,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    index: UiNodeIndex,
) -> Result<BTreeMap<SlotPath, OutputPin<TypedAtConstruction>>> {
    let mut wired = BTreeMap::new();
    for connection in ui_graph.connections.iter().filter(|c| c.to == index) {
        let outputs = producers
            .get(&connection.from)
            .internal_context("it is fed by a node that has not been built yet")?;
        let producer = output_at(graph, outputs, &connection.from_output)
            .with_context(|| format!("reading the wire into '{}'", connection.to_input))?;
        wired.insert(connection.to_input.clone(), producer);
    }
    Ok(wired)
}

/// Connects each input of `node` that `wiring` wires or composes: from its
/// wire, or composed from its members' wires and its rest. Errs on a wire
/// into an input or member its scene no longer declares.
fn connect_inputs(graph: &mut DataGraph, node: &mut dyn DataNode, wiring: &Wiring) -> Result<()> {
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
            SlotType::Bundle { bundle, optional } if composed.contains(&input) => {
                Some(compose(graph, wiring, &input, bundle, *optional, None)?)
            }
            _ => wired.get(&input).cloned(),
        };
        if let Some(producer) = producer {
            node.input_pin(input.slot.as_str())?
                .connect(producer)
                .fix(format!(
                    "remove the wire into '{input}', or plug in an output of the type it expects"
                ))?;
        }
    }
    Ok(())
}

/// What split inputs are composed from: the producers wired into the UiNode,
/// by the input or member they plug into, and the inputs and members
/// composed from their members.
struct Wiring<'a> {
    /// The UiNode's instance label: what scopes the variables plugging its
    /// unwired members.
    scope: &'a str,
    wired: &'a BTreeMap<SlotPath, OutputPin<TypedAtConstruction>>,
    composed: &'a BTreeSet<SlotPath>,
}

/// The Bundle at `path`, composed from its members: each from the wire into
/// it, else from the rest - the wire into `path` itself, else `rest`, what
/// the Bundle holding it takes it from. A value member with neither is
/// plugged with a variable; any other is an error naming it.
fn compose(
    graph: &mut DataGraph,
    wiring: &Wiring,
    path: &SlotPath,
    bundle: &Bundle,
    optional: bool,
    rest: Option<OutputPin<TypedAtConstruction>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let rest = wiring.wired.get(path).cloned().or(rest);
    let mut composed = DtnBundle::with_optional(bundle.clone(), optional);
    // The scope of the variables plugging its unwired members, one per UiNode
    // and member path.
    // TODO(Slots) the editor sets no value on a member's pin yet: these
    // variables stay at their defaults.
    composed.label = Some(format!("{} {path}", wiring.scope));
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
                )?)
            }
            _ => match wire {
                Some(wire) => Some(wire),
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
    plug_unwired_value_inputs_with_variables(graph, &mut composed)?;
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

/// The UiNodes `root` depends on, dependency-first (a post-order walk up the
/// wires). Errors on a cycle, which a `DataGraph` cannot express.
fn upstream_of_root(ui_graph: &UiGraph) -> Result<Vec<UiNodeIndex>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        InProgress,
        Done,
    }

    fn visit(
        ui_graph: &UiGraph,
        index: UiNodeIndex,
        marks: &mut HashMap<UiNodeIndex, Mark>,
        order: &mut Vec<UiNodeIndex>,
    ) -> Result<()> {
        match marks.get(&index) {
            Some(Mark::Done) => return Ok(()),
            Some(Mark::InProgress) => {
                let name = node_at(ui_graph, index).map_or("?", |node| &node.instance_label);
                return Err(
                    user_error!("the nodes form a cycle, passing through '{name}'")
                        .fix("remove one of the wires in the loop"),
                );
            }
            None => {}
        }
        node_at(ui_graph, index)?; // Reject a dangling index before recursing.
        marks.insert(index, Mark::InProgress);
        for connection in ui_graph.connections.iter().filter(|c| c.to == index) {
            visit(ui_graph, connection.from, marks, order)?;
        }
        marks.insert(index, Mark::Done);
        order.push(index);
        Ok(())
    }

    let mut order = Vec::new();
    visit(ui_graph, ui_graph.root, &mut HashMap::new(), &mut order)?;
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glsl_utils::NAGA_STACK_SIZE;
    use isf::IsfSource;
    use runtime::operations::Module;
    use scene_format::CallableScene;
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
    /// placements share its function and the variables it declares, and each
    /// keeps its own state, under its own call path.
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
            scenes.insert(CallableScene::from_source(id, name, 0, isf));
        }
        scenes
    }

    fn ui_node(scene: SceneId, instance_label: &str) -> UiNode {
        UiNode {
            instance_label: instance_label.into(),
            authored_id: AuthoredId(utils::stable_hash(instance_label)),
            scene,
            update_rate: UpdateRate::EveryFrame,
            split_inputs: BTreeSet::new(),
            picks: BTreeMap::new(),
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
        }
    }

    /// `text`, a slot or a member of one: `pair.a`.
    fn path(text: &str) -> SlotPath {
        SlotPath::parse(text).unwrap()
    }

    /// The graph is only worth anything if it reaches an executable module, so
    /// every case goes all the way through the compiler rather than inspecting
    /// the `DataGraph` (whose shape nobody depends on).
    fn compile(ui_graph: &UiGraph) -> Result<()> {
        compile_against(ui_graph, &scenes())?;
        Ok(())
    }

    fn compile_against(ui_graph: &UiGraph, scenes: &CallableScenes) -> Result<Module> {
        Ok(compile_with_warnings(ui_graph, scenes)?.0)
    }

    /// Built, then compiled as the app compiles it: in a task, on workers
    /// with the stack naga needs. Also the warnings of the build and of the
    /// compile.
    fn compile_with_warnings(
        ui_graph: &UiGraph,
        scenes: &CallableScenes,
    ) -> Result<(Module, Vec<Error>)> {
        let (graph, mut warnings) = build_data_graph(ui_graph, scenes)?;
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
        let ui_graph = UiGraph {
            nodes: vec![ui_node(GENERATOR_ID, "generator")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        compile(&ui_graph).unwrap();
    }

    /// Two placements of one ISF share the variable-ID scope of their unwired
    /// pins unless their labels differ, and codegen rejects the collision. The
    /// editor gives each placed UiNode its own label precisely to avoid this -
    /// see `Node Identity.md`.
    #[test]
    fn two_placements_of_the_same_scene_compile() {
        let ui_graph = UiGraph {
            nodes: vec![
                ui_node(GENERATOR_ID, "generator 1"),
                ui_node(POST_ID, "post"),
                ui_node(GENERATOR_ID, "generator 2"),
            ],
            connections: vec![wire(0, 1, "input_image")],
            root: UiNodeIndex(1),
        };
        // UiNode 2 is not upstream of the root, so it must not even be built -
        // but the two labels are what keeps the first two from colliding.
        compile(&ui_graph).unwrap();

        let both_upstream = UiGraph {
            connections: vec![wire(0, 1, "input_image"), wire(2, 1, "input_image")],
            ..ui_graph
        };
        compile(&both_upstream).unwrap();
    }

    #[test]
    fn two_instances_sharing_a_label_are_rejected() {
        let ui_graph = UiGraph {
            nodes: vec![
                ui_node(GENERATOR_ID, "same"),
                ui_node(POST_ID, "post"),
                ui_node(GENERATOR_ID, "same"),
            ],
            connections: vec![wire(0, 1, "input_image"), wire(2, 1, "input_image")],
            root: UiNodeIndex(1),
        };
        assert!(compile(&ui_graph).is_err());
    }

    /// An image pin the user left alone is filled in, so a post-process on its
    /// own is a valid graph rather than a compile error.
    #[test]
    fn unwired_post_process_compiles() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(POST_ID, "post")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        compile(&ui_graph).unwrap();
    }

    /// Two placements of an ISF with a `PERSISTENT` buffer and `TIME` call
    /// one function, whose builtins it declares once, each call keeping its
    /// own state.
    #[test]
    fn two_placements_of_a_stateful_scene_call_one_function() {
        let scenes = scenes();
        let alone = UiGraph {
            nodes: vec![ui_node(TRAIL_ID, "trail")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        let twice = UiGraph {
            nodes: vec![ui_node(TRAIL_ID, "trail 1"), ui_node(TRAIL_ID, "trail 2")],
            connections: vec![wire(0, 1, "input_image")],
            root: UiNodeIndex(1),
        };
        let function_count = |ui_graph| {
            compile_against(ui_graph, &scenes)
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
            scenes.insert(CallableScene::from_source(TRAIL_ID, name, 0, isf));
            let ui_graph = UiGraph {
                nodes: vec![ui_node(TRAIL_ID, "trail")],
                connections: vec![],
                root: UiNodeIndex(0),
            };
            let module = compile_against(&ui_graph, &scenes).unwrap();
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
        let ui_graph = UiGraph {
            nodes: vec![ui_node(GENERATOR_ID, "generator")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        let module = || {
            let scene = scenes.get(GENERATOR_ID).unwrap();
            scene
                .callee(&BoundSlots::default())
                .compiled()
                .unwrap()
                .module
                .clone()
        };
        compile_against(&ui_graph, &scenes).unwrap();
        let first = module();
        compile_against(&ui_graph, &scenes.clone()).unwrap();
        let second = module();
        assert!(Arc::ptr_eq(&first, &second));
    }

    /// A scene that does not compile is reported on the UiNode placing it,
    /// though the scenes compile together.
    #[test]
    fn a_scene_that_does_not_compile_points_at_its_node() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(POST_ID, "post"), ui_node(BROKEN_ID, "broken")],
            connections: vec![wire(1, 0, "input_image")],
            root: UiNodeIndex(0),
        };
        let error = compile_against(&ui_graph, &scenes()).unwrap_err();
        assert_eq!(
            error.find::<AuthoredId>(),
            Some(&ui_graph.nodes[1].authored_id)
        );
    }

    /// A scene that compiles degraded warns on the UiNode placing it.
    #[test]
    fn a_scene_s_warning_points_at_its_node() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(READS_EARLY_ID, "reads early")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        let (_, warnings) = compile_with_warnings(&ui_graph, &scenes()).unwrap();
        let [warning] = warnings.as_slice() else {
            panic!("expected one warning, got {warnings:?}");
        };
        assert_eq!(
            warning.find::<AuthoredId>(),
            Some(&ui_graph.nodes[0].authored_id)
        );
    }

    #[test]
    fn unknown_scene_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(MISSING_ID, "missing")],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        assert!(compile(&ui_graph).is_err());
    }

    #[test]
    fn unknown_input_name_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(GENERATOR_ID, "gen"), ui_node(POST_ID, "post")],
            connections: vec![wire(0, 1, "nope")],
            root: UiNodeIndex(1),
        };
        assert!(compile(&ui_graph).is_err());
    }

    #[test]
    fn a_cycle_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![ui_node(POST_ID, "a"), ui_node(POST_ID, "b")],
            connections: vec![wire(0, 1, "input_image"), wire(1, 0, "input_image")],
            root: UiNodeIndex(1),
        };
        assert!(compile(&ui_graph).is_err());
    }

    #[test]
    fn a_dangling_root_is_an_error() {
        let ui_graph = UiGraph {
            nodes: vec![],
            connections: vec![],
            root: UiNodeIndex(0),
        };
        assert!(compile(&ui_graph).is_err());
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
        use runtime::operations::{OpCall, OpForEachRow, RowArgument};
        use scene_format::SceneFormat;
        use slots::prelude::{IntegerValue, NumberValue, PathValue};
        use slots::{
            Accepts, BundleContract, Encoding, FloatWidth, InputSlot, InputSlotContract, IntWidth,
            Interface, OutputSlot, OutputSlotContract, Produces, SimpleType, SlotId, TypeKind,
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

        impl SceneFormat for NumberScene {
            fn recognizes(_: &Path) -> bool {
                false
            }

            fn read(_: &Path) -> Result<Self> {
                unimplemented!("a test scene has no file")
            }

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
                        let SlotType::Bundle { bundle, .. } =
                            interface.outputs[0].contract.slot_type()
                        else {
                            unreachable!("a Bundle contract is a Bundle");
                        };
                        let path = graph.add_node(DtnConstant::new(PathValue::new("rows.csv")));
                        let mut rows = DtnLoadCsv::new(bundle)?;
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
            ] {
                scenes.insert(CallableScene::from_source(id, name, 0, scene));
            }
            // Takes any Table, generic, and outputs its first rows: the
            // same Table.
            let first_rows = BuiltInSource {
                id: "table.keep_first_rows".to_owned(),
            };
            scenes.insert(CallableScene::from_source(
                FIRST_ROWS_ID,
                "first rows",
                0,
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
                scenes.insert(CallableScene::from_source(id, name, 0, source));
            }
            scenes
        }

        /// Rows of a number `x` and an integer `n` into Call on each row,
        /// `picked` for its function.
        fn rows_on_each_row(picked: Option<SceneId>) -> UiGraph {
            let mut on_each_row = ui_node(ON_EACH_ROW_ID, "on each row");
            on_each_row
                .picks
                .extend(picked.map(|picked| (id("function"), picked)));
            UiGraph {
                nodes: vec![ui_node(ROWS_ID, "rows"), on_each_row],
                connections: vec![connection(0, "rows", 1, "table")],
                root: UiNodeIndex(1),
            }
        }

        /// The scene picked for a function slot is called: it compiles with
        /// the graph, whichever fitting scene is picked.
        #[test]
        fn the_scene_picked_for_a_function_slot_is_called() {
            for picked in [DOUBLE_X_ID, TAKES_NUMBER_ID] {
                let scenes = number_scenes();
                compile_against(&rows_on_each_row(Some(picked)), &scenes).unwrap();
                let callee = scenes.get(picked).unwrap().callee(&BoundSlots::default());
                assert!(callee.compiled().is_ok(), "{picked}");
            }
        }

        /// No scene picked, one gone, or one that does not fit the slot is
        /// the user's to fix, on the UiNode.
        #[test]
        fn a_missing_gone_or_misfit_pick_is_an_error_on_its_ui_node() {
            for picked in [None, Some(MISSING_ID), Some(DOUBLE_Z_ID), Some(PAIR_ID)] {
                let ui_graph = rows_on_each_row(picked);
                let error = build_data_graph(&ui_graph, &number_scenes()).unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::User, "{picked:?}");
                assert_eq!(
                    error.find::<AuthoredId>(),
                    Some(&ui_graph.nodes[1].authored_id),
                    "{picked:?}"
                );
            }
        }

        /// Each call of an entry function, by the label of the UiNode placing it.
        type CallsByLabel = BTreeMap<String, (OpIndex, OpCall)>;

        /// `graph` compiled: its entry function, and each call in it, by
        /// the label of the UiNode placing it.
        fn calls(ui_graph: &UiGraph) -> Result<(Arc<Function>, CallsByLabel)> {
            let module = compile_against(ui_graph, &number_scenes())?;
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
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(FIRST_ROWS_ID, "first"),
                    ui_node(FIRST_ROWS_ID, "second"),
                ],
                connections: vec![
                    connection(0, "rows", 1, "table"),
                    connection(1, "kept", 2, "table"),
                ],
                root: UiNodeIndex(2),
            };
            let scenes = number_scenes();
            let (graph, _) = build_data_graph(&ui_graph, &scenes).unwrap();
            let rows_type = scenes.interface(ROWS_ID).unwrap().outputs[0]
                .contract
                .slot_type();
            let [output] = &graph.output_pin_specs()[..] else {
                panic!("the graph has one output");
            };
            assert_eq!(output.data_type, DataType::Slot(rows_type));
            compile_against(&ui_graph, &scenes).unwrap();
        }

        /// The calls per row of a compiled graph's entry function, in order.
        fn per_row_ops(ui_graph: &UiGraph) -> Result<Vec<OpForEachRow>> {
            let module = compile_against(ui_graph, &number_scenes())?;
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
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(TAKES_NUMBER_ID, "takes number"),
                ],
                connections: vec![connection(0, "rows", 1, "x")],
                root: UiNodeIndex(1),
            };
            let (graph, _) = build_data_graph(&ui_graph, &number_scenes()).unwrap();
            let [output] = &graph.output_pin_specs()[..] else {
                panic!("the graph has one output");
            };
            assert_eq!(output.data_type, DataType::NUMBER_BUFFER);
            let [per_row] = &per_row_ops(&ui_graph).unwrap()[..] else {
                panic!("one UiNode is applied to every row");
            };
            assert!(matches!(per_row.arguments[..], [RowArgument::Row { .. }]));
            assert_eq!(per_row.placed_by, Some(ui_graph.nodes[1].authored_id));
        }

        /// The input wired one value gives it to every row.
        #[test]
        fn an_input_wired_one_value_is_shared_by_every_row() {
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(FIVE_ID, "five"),
                    ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes number and factor"),
                ],
                connections: vec![
                    connection(0, "rows", 2, "x"),
                    connection(1, "n", 2, "factor"),
                ],
                root: UiNodeIndex(2),
            };
            let [per_row] = &per_row_ops(&ui_graph).unwrap()[..] else {
                panic!("one UiNode is applied to every row");
            };
            assert!(matches!(
                per_row.arguments[..],
                [RowArgument::Row { .. }, RowArgument::Shared(_)]
            ));
        }

        /// A UiNode applied to every row gives a column, which applies the
        /// next UiNode taking one value to every row in turn.
        #[test]
        fn a_column_out_of_one_ui_node_applied_per_row_feeds_the_next_per_row() {
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(TAKES_NUMBER_ID, "first"),
                    ui_node(TAKES_NUMBER_AND_FACTOR_ID, "second"),
                ],
                connections: vec![connection(0, "rows", 1, "x"), connection(1, "out", 2, "x")],
                root: UiNodeIndex(2),
            };
            assert_eq!(per_row_ops(&ui_graph).unwrap().len(), 2);
        }

        /// A Table with no column for the input is the user's to fix: by
        /// name, or a role; a column of integers does not feed a number.
        #[test]
        fn a_table_with_no_column_for_the_input_is_an_error() {
            for input in ["factor", "x"] {
                let ui_graph = UiGraph {
                    nodes: vec![
                        ui_node(ROWS_ID, "rows"),
                        ui_node(FIRST_ROWS_ID, "first"),
                        ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                    ],
                    connections: vec![
                        connection(0, "rows", 1, "table"),
                        connection(1, "kept.n", 2, input),
                    ],
                    root: UiNodeIndex(2),
                };
                let error = build_data_graph(&ui_graph, &number_scenes()).unwrap_err();
                assert_eq!(error.kind(), utils::ErrorKind::User, "{input}");
            }
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(ROWS_ID, "rows"),
                    ui_node(TAKES_NUMBER_AND_FACTOR_ID, "takes"),
                ],
                connections: vec![connection(0, "rows", 1, "factor")],
                root: UiNodeIndex(1),
            };
            let error = build_data_graph(&ui_graph, &number_scenes()).unwrap_err();
            assert_eq!(error.kind(), utils::ErrorKind::User);
        }

        /// A generic input wired nothing has no type to be bound to.
        #[test]
        fn a_generic_input_wired_nothing_is_an_error() {
            let ui_graph = UiGraph {
                nodes: vec![ui_node(FIRST_ROWS_ID, "first")],
                connections: vec![],
                root: UiNodeIndex(0),
            };
            assert!(build_data_graph(&ui_graph, &number_scenes()).is_err());
        }

        /// A wire from the member `a` of a split output reads that member's
        /// output of the call alone.
        #[test]
        fn a_wire_from_an_output_member_reads_that_member_alone() {
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(PAIR_ID, "pair"),
                    ui_node(TAKES_NUMBER_ID, "takes number"),
                ],
                connections: vec![connection(0, "pair.a", 1, "x")],
                root: UiNodeIndex(1),
            };
            let (_, calls) = calls(&ui_graph).unwrap();
            let (pair, _) = calls["pair"];
            assert_eq!(arguments(&calls["takes number"].1), [output_of(pair, 0)]);
        }

        /// Each member of a split input takes the wire into it, from two
        /// producers.
        #[test]
        fn a_split_input_is_composed_from_the_wires_into_its_members() {
            let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
            takes_pair.split_inputs.insert(path("pair"));
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(PAIR_ID, "pair"),
                    takes_pair,
                ],
                connections: vec![
                    connection(0, "n", 2, "pair.a"),
                    connection(1, "pair.b", 2, "pair.b"),
                ],
                root: UiNodeIndex(2),
            };
            let (_, calls) = calls(&ui_graph).unwrap();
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
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(PAIR_ID, "pair"),
                    takes_pair,
                ],
                connections: vec![
                    connection(0, "n", 2, "pair.a"),
                    connection(1, "pair", 2, "pair"),
                ],
                root: UiNodeIndex(2),
            };
            let (_, calls) = calls(&ui_graph).unwrap();
            let (five, _) = calls["five"];
            let (pair, _) = calls["pair"];
            assert_eq!(
                arguments(&calls["takes pair"].1),
                [output_of(five, 0), output_of(pair, 1)]
            );
        }

        /// A split input with nothing wired plugs each value member with a
        /// variable of its own.
        #[test]
        fn an_unwired_value_member_is_plugged_with_a_variable() {
            let mut takes_pair = ui_node(TAKES_PAIR_ID, "takes pair");
            takes_pair.split_inputs.insert(path("pair"));
            let ui_graph = UiGraph {
                nodes: vec![takes_pair],
                connections: Vec::new(),
                root: UiNodeIndex(0),
            };
            let (function, calls) = calls(&ui_graph).unwrap();
            let arguments = arguments(&calls["takes pair"].1);
            assert!(
                arguments
                    .iter()
                    .all(|argument| matches!(argument, Operand::Variable(_)))
            );
            assert_eq!(function.variables.len(), 2);
        }

        /// A wire into a member of an input composes it, split or not: the
        /// member left unwired is plugged.
        #[test]
        fn a_wire_into_a_member_composes_its_input() {
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(TAKES_PAIR_ID, "takes pair"),
                ],
                connections: vec![connection(0, "n", 1, "pair.a")],
                root: UiNodeIndex(1),
            };
            let (_, calls) = calls(&ui_graph).unwrap();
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
            let ui_graph = UiGraph {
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
                root: UiNodeIndex(2),
            };
            let (_, calls) = calls(&ui_graph).unwrap();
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
            let ui_graph = UiGraph {
                nodes: vec![takes_number],
                connections: Vec::new(),
                root: UiNodeIndex(0),
            };
            calls(&ui_graph).unwrap();
        }

        /// A wire into a member the input does not have is the user's to
        /// fix, as one into an input the UiNode does not have is.
        #[test]
        fn a_wire_into_a_missing_member_is_an_error() {
            let ui_graph = UiGraph {
                nodes: vec![
                    ui_node(FIVE_ID, "five"),
                    ui_node(TAKES_PAIR_ID, "takes pair"),
                ],
                connections: vec![connection(0, "n", 1, "pair.c")],
                root: UiNodeIndex(1),
            };
            assert!(calls(&ui_graph).is_err());
        }
    }
}
