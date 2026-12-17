use super::interface::{
    function_of_a_position_2d_output, particle_scene_interface, particle_system,
};
use super::system_ui_nodes::{Member, MemberKind, Pack, ParticleSystemUiNodes, at_member, at_pack};
use super::{IMAGE_OUTPUT, MIN_RATE_INPUT, PARTICLES_OUTPUT, ParticleSceneParts};
use crate::ui_graph::place::{SceneLowering, verify_functions_wired};
use crate::ui_graph::{InputsFrom, UiNodeIndex};
use crate::ui_node_kind::graph_ui_node_pin_id;
use crate::{AuthoredSceneKind, Placement};
use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::image::HirAddedImages;
use compiler::ir::{HirConstant, argument_pin};
use compiler::particles::{HirParticleSystem, ParticleRuleInstance, RuleInputKind};
use compiler::pin::PinType;
use compiler::pin::{
    InputPin, InputPinGroup, InputPinView, IntoOutputPin, OutputPin, OutputPins,
    TypedAtConstruction,
};
use compiler::plug_unwired_value_inputs_with_stored_reads;
use runtime::AuthoredId;
use runtime::operations::prelude::{DtyColorImage, DtyFrequency};
use runtime::{UiNodePath, ValueKey};
use scene_format::{
    ImplicitInput, PlacementWiring, Target, Wire, binding_of, connect_and_plug, converted_producer,
};
use slots::prelude::Value;
use slots::{Dimension, Interface, LiftedAlpha, SlotId, SlotPath, refused_wire_into_value_only};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, internal_error, user_error};

/// What lowering a particle scene built: the graph, each output by id, and
/// the warnings of its UiNodes' scenes and wires.
struct LoweredParticles {
    graph: HirGraph,
    outputs: Vec<(SlotId, OutputPin<TypedAtConstruction>)>,
    warnings: Vec<Error>,
}

/// The `HirGraph` of a particle scene of `interface` (its
/// `particle_scene_interface`), for `bound`: a parameter per input, in
/// order; its outputs as `interface` lists them.
pub(crate) fn build_particle_scene_graph(
    parts: ParticleSceneParts,
    interface: &Interface,
    bound: &BoundSlots,
) -> Result<(HirGraph, Vec<Error>)> {
    let mut graph = HirGraph::new();
    let (mut parameters, _) = graph.declare_parameters_by_id(&interface.inputs, &bound.types)?;
    let min_rate = parameters
        .remove(&SlotId::new(MIN_RATE_INPUT)?)
        .internal_context("a particle scene's parameters hold its minimum rate")?
        .try_typed::<DtyFrequency>()?;
    let mut lowered = lower_particles(parts, graph, InputsFrom::Parameters(parameters), min_rate)?;
    for output in &interface.outputs {
        let (_, producer) = (lowered.outputs.iter())
            .find(|(id, _)| *id == output.contract.id)
            .with_internal_context(|| format!("no output '{}' was built", output.contract.id))?;
        lowered
            .graph
            .add_output(output.contract.id.as_str(), producer.clone());
    }
    crate::ui_graph::verify_reads_only_declared_roles(&lowered.graph, interface)?;
    Ok((lowered.graph, lowered.warnings))
}

/// The `HirGraph` showing a particle scene on its own, its Input UiNodes
/// and its minimum rate at their defaults: its renderers' images, added.
pub fn build_particle_preview_graph(parts: ParticleSceneParts) -> Result<(HirGraph, Vec<Error>)> {
    let interface = particle_scene_interface(&ParticleSystemUiNodes::of(parts))?;
    let min_rate = interface
        .input(MIN_RATE_INPUT)
        .and_then(|input| input.fields(Dimension::Two).default.clone())
        .internal_context("a particle scene's minimum rate has a default")?;
    let Value::Frequency(min_rate) = min_rate else {
        return Err(internal_error!(
            "a particle scene's minimum rate is no frequency"
        ));
    };
    let mut graph = HirGraph::new();
    let min_rate = graph.add_node(HirConstant::new(min_rate));
    let mut lowered = lower_particles(parts, graph, InputsFrom::Defaults, min_rate)?;
    let shown = (lowered.outputs.iter())
        .find(|(id, _)| id.as_str() == IMAGE_OUTPUT)
        .map(|(_, producer)| producer.clone())
        .internal_context("a particle scene outputs no image")?;
    lowered.graph.set_output(shown);
    Ok((lowered.graph, lowered.warnings))
}

/// Its system and what it reads into `graph`, its Input UiNodes giving what
/// `inputs` says and its system stepping at least at `min_rate`.
fn lower_particles(
    parts: ParticleSceneParts,
    mut graph: HirGraph,
    inputs: InputsFrom,
    min_rate: OutputPin<DtyFrequency>,
) -> Result<LoweredParticles> {
    let compiled = parts.ui_graph;
    let system_nodes = ParticleSystemUiNodes::of(parts);
    system_nodes.verify()?;
    let (mut scenes, mut warnings) = lower_scenes(&system_nodes, &mut graph, inputs)?;
    let (rule_wires, warned) = wire_rules(&system_nodes, &mut graph, &mut scenes)?;
    warnings.extend(warned);
    let mut sources = system_nodes.sources()?;
    for rule in &mut sources.rules {
        let member = (system_nodes.member(&rule.id))
            .with_internal_context(|| format!("the rule {} is no member", rule.id))?;
        lift_wired_functions(rule, rule_wires.get(&rule.id))
            .map_err(at_member(compiled, member))?;
    }
    let mut system = particle_system(parts, &system_nodes, sources)?;
    system.min_rate_input()?.connect(min_rate);
    warnings.extend(connect_members(
        &system_nodes,
        &mut graph,
        &mut scenes,
        &mut system,
        rule_wires,
    )?);
    plug_unwired_rule_inputs(&system_nodes, &mut graph, &mut system)?;
    for (table_source, warning) in system.left_out_columns() {
        let member = (system_nodes.member(&table_source))
            .with_internal_context(|| format!("the Table's UiNode {table_source} is no member"))?;
        warnings.push(at_member(compiled, member)(warning));
    }
    let drawn_tables = (system_nodes.renderers())
        .filter(|(_, renderer)| renderer.drawn_table.is_some())
        .count();
    let drawn_ids: Vec<SlotId> = (0..drawn_tables)
        .map(|index| Ok(system.drawn_output(index)?.0))
        .collect::<Result<_>>()?;
    let system_outputs = graph.add_node(system);
    let mut outputs: Vec<(SlotId, OutputPin<TypedAtConstruction>)> = (system_outputs.iter())
        .map(|(name, producer)| Ok((SlotId::new(name)?, producer.clone())))
        .collect::<Result<_>>()?;
    let (image, warned) = renderers_image(
        &system_nodes,
        &mut graph,
        &mut scenes,
        &system_outputs,
        &drawn_ids,
    )?;
    warnings.extend(warned);
    outputs.push((SlotId::new(IMAGE_OUTPUT)?, image));
    Ok(LoweredParticles {
        graph,
        outputs,
        warnings,
    })
}

/// The renderers of `system_nodes` into `graph`, each drawing the particle Table of
/// `system_outputs` it draws - the one of `drawn_ids` its filter numbers, or all of them - and
/// their images added; with none, the implicit renderer's image. Also their warnings.
fn renderers_image<'a>(
    system_nodes: &ParticleSystemUiNodes<'a>,
    graph: &mut HirGraph,
    scenes: &mut LoweredScenes<'a>,
    system_outputs: &OutputPins,
    drawn_ids: &[SlotId],
) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
    let compiled = system_nodes.parts.ui_graph;
    let particles = system_outputs.output_pin_named(PARTICLES_OUTPUT)?;
    let drawn = (drawn_ids.iter())
        .map(|id| system_outputs.output_pin_named(id.as_str()))
        .collect::<Result<Vec<_>>>()?;
    let mut images = Vec::new();
    let mut warnings = Vec::new();
    for (member, renderer) in system_nodes.renderers() {
        let drawn_particles = match renderer.drawn_table {
            Some(table) => (drawn.get(table).cloned())
                .internal_context("a filtered renderer without its drawn Table")?,
            None => particles.clone(),
        };
        let scene = (scenes.get_mut(member.id().enclosing()))
            .internal_context("a scene of a particle system not lowered")?;
        let located = at_member(compiled, member);
        let (image, warned) =
            place_renderer(scene, member.index, graph, drawn_particles).map_err(&located)?;
        warnings.extend(warned.into_iter().map(&located));
        images.push(image);
    }
    let image = if images.is_empty() {
        let renderer = (compiled.renderer.as_ref()).ok_or_else(|| {
            user_error!("nothing draws the particles")
                .fix("place a renderer, such as Sprites, in the particle scene")
        })?;
        let root = (scenes.get_mut(&[][..]))
            .internal_context("the particle scene compiled was not lowered")?;
        let (image, warned) = place_implicit_renderer(root, renderer, graph, particles)?;
        warnings.extend(warned);
        image
    } else {
        added_images(graph, images)?
    };
    Ok((image, warnings))
}

/// Each scene of a system lowered, by the pack UiNodes inlining it (none for the scene compiled).
type LoweredScenes<'a> = HashMap<Vec<AuthoredId>, SceneLowering<'a>>;

/// The scene inlined by the pack UiNodes `path`, lowered.
fn lowered_scene<'s, 'a>(
    scenes: &'s mut LoweredScenes<'a>,
    path: &[AuthoredId],
) -> Result<&'s mut SceneLowering<'a>> {
    scenes
        .get_mut(path)
        .internal_context("a scene of a particle system not lowered")
}

/// The UiNodes the system of `system_nodes` reads, of each of its scenes, into `graph`: those of
/// the scene compiled, its Input UiNodes giving what `inputs` says, then each pack's, its Input
/// UiNodes giving what is wired into the pack. Also their warnings, each a pack's named by the
/// pack.
fn lower_scenes<'a>(
    system_nodes: &'a ParticleSystemUiNodes,
    graph: &mut HirGraph,
    inputs: InputsFrom,
) -> Result<(LoweredScenes<'a>, Vec<Error>)> {
    let compiled = system_nodes.parts.ui_graph;
    let (lowered, mut warnings) =
        lower_scene(system_nodes, system_nodes.parts, Vec::new(), graph, inputs)?;
    let mut scenes = LoweredScenes::from([(Vec::new(), lowered)]);
    for pack in &system_nodes.packs {
        let located = at_pack(compiled, pack);
        let host = lowered_scene(&mut scenes, pack.id.enclosing())?;
        let (parameters, warned) = pack_parameters(pack, host, graph).map_err(&located)?;
        warnings.extend(warned.into_iter().map(&located));
        let (lowered, warned) = lower_scene(
            system_nodes,
            pack.scene.parts(),
            pack.id.ui_nodes(),
            graph,
            InputsFrom::Parameters(parameters),
        )
        .map_err(&located)?;
        warnings.extend(warned.into_iter().map(&located));
        scenes.insert(pack.id.ui_nodes(), lowered);
    }
    Ok((scenes, warnings))
}

/// The UiNodes of `parts`, inlined by the pack UiNodes `enclosing`, that the system of
/// `system_nodes` reads into `graph`, its Input UiNodes giving what `inputs` says: the scene
/// lowered, and their warnings.
fn lower_scene<'a>(
    system_nodes: &ParticleSystemUiNodes,
    parts: ParticleSceneParts<'a>,
    enclosing: Vec<AuthoredId>,
    graph: &mut HirGraph,
    inputs: InputsFrom,
) -> Result<(SceneLowering<'a>, Vec<Error>)> {
    let read: HashSet<UiNodeIndex> = (system_nodes.ui_nodes_read(&enclosing).into_iter()).collect();
    let wanted: Vec<UiNodeIndex> = (parts.ui_graph.connections.iter())
        .filter(|wire| read.contains(&wire.to))
        .map(|wire| wire.from)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut lowering = SceneLowering::new(
        parts.ui_graph,
        parts.scenes,
        AuthoredSceneKind::Particles,
        enclosing,
        inputs,
    );
    let warnings = lowering.lower(graph, &wanted)?;
    Ok((lowering, warnings))
}

/// What is wired into the members of `system_nodes` - its population, its Table spawners and its
/// rules - into `system`'s inputs, each from what lowering its scene built. Also the warnings of
/// their wires, each named by its UiNode.
fn connect_members(
    system_nodes: &ParticleSystemUiNodes,
    graph: &mut HirGraph,
    scenes: &mut LoweredScenes,
    system: &mut HirParticleSystem,
    mut rule_wires: RuleWires,
) -> Result<Vec<Error>> {
    let compiled = system_nodes.parts.ui_graph;
    let mut warnings = Vec::new();
    for member in &system_nodes.members {
        let scene = lowered_scene(scenes, member.id().enclosing())?;
        let located = at_member(compiled, member);
        let mut table_wired_into =
            |graph: &mut HirGraph| -> Result<OutputPin<TypedAtConstruction>> {
                let (wires, _) = (scene.feeds_into(graph, member.index, None)).map_err(&located)?;
                let wire = (wires.get(&SlotPath::of_slot(graph_ui_node_pin_id())))
                    .internal_context("a Table of particles has no wire into it")?;
                Ok(wire.producer.clone())
            };
        match &member.kind {
            // At most one: two are a conflict, which `particle_system` refuses.
            MemberKind::Population(_) => {
                system.population()?.connect(table_wired_into(graph)?)?;
            }
            MemberKind::TableSpawner(spawner) => {
                system
                    .table_spawner(&spawner.id)?
                    .connect(table_wired_into(graph)?)?;
            }
            MemberKind::Rule(_) => {
                let wires = rule_wires.remove(member.id()).unwrap_or_default();
                let warned = connect_rule_inputs(member, wires, graph, system).map_err(&located)?;
                warnings.extend(warned.into_iter().map(&located));
            }
            MemberKind::Renderer(_) => {}
        }
    }
    Ok(warnings)
}

/// What each Input UiNode of a pack's scene gives, by its id.
type PackParameters = BTreeMap<SlotId, OutputPin<TypedAtConstruction>>;

/// What each Input UiNode of the particle scene `pack` places gives, by its id: what is wired
/// into the pack's input of that id in `host`, its host's scene lowered - its members split, as
/// a scene placed in a graph composes them - else what is set on it, as any UiNode's unwired
/// input (an image transparent). Also the warnings of its wires.
fn pack_parameters(
    pack: &Pack,
    host: &mut SceneLowering,
    graph: &mut HirGraph,
) -> Result<(PackParameters, Vec<Error>)> {
    let pins = pack.pins;
    let node = host.ui_node(pack.ui_node)?;
    let (wired, mut warnings) = host.feeds_into(graph, pack.ui_node, Some(pins))?;
    let binding = binding_of(pins, &wired, None)?;
    // The pins of its scene's run-time inputs, connected as a scene placed in a graph has its
    // inputs connected, then read by its Input UiNodes.
    let mut arguments: Vec<InputPin<TypedAtConstruction>> = (pins.inputs.iter())
        .filter(|input| !input.contract.compile_time)
        .map(|input| argument_pin(input, &binding.bound_types))
        .collect::<Result<_>>()?;
    let wiring = PlacementWiring::new(
        (host.host.scene, node.id().as_authored()),
        &(node.placement())
            .internal_context("a pack placing no scene")?
            .values_set_by_owner,
        pins,
        &binding.bound_types,
        &wired,
        Some(&node.split_inputs),
    );
    warnings.extend(connect_and_plug(graph, &mut arguments, &wiring)?);
    let parameters = (arguments.iter())
        .map(|pin| {
            let producer = pin.producer().ok_or_else(|| {
                user_error!("nothing is wired into '{}'", InputPinView::label(pin))
                    .fix("wire into it what the scene it places takes")
            })?;
            Ok((SlotId::new(InputPinView::name(pin))?, producer))
        })
        .collect::<Result<_>>()?;
    Ok((parameters, warnings))
}

/// Plugs each value input of `system`'s rules nothing is wired into with the entry of the value
/// store its UiNode's input is keyed by, as any UiNode's - a pack's rule's, in the scene the pack
/// places. A function input has its default function wired already (`connect_rule_inputs`).
fn plug_unwired_rule_inputs(
    system_nodes: &ParticleSystemUiNodes,
    graph: &mut HirGraph,
    system: &mut HirParticleSystem,
) -> Result<()> {
    let owners: HashMap<String, (UiNodePath, SlotId)> = (system.input_pins().iter())
        .filter_map(|pin| {
            let (rule, slot) = system.rule_of_input(pin.name())?;
            Some((pin.name().to_owned(), (rule.clone(), slot.clone())))
        })
        .collect();
    plug_unwired_value_inputs_with_stored_reads(graph, system, |pin| {
        let (rule, slot) = owners.get(pin).with_internal_context(|| {
            format!("the particle system's input '{pin}' is no rule's")
        })?;
        let member = (system_nodes.member(rule))
            .with_internal_context(|| format!("the rule {rule} is no member"))?;
        Ok((
            ValueKey::AuthoredValue {
                scene: member.parts.ui_graph.scene,
                of: rule.own(),
                slot: SlotPath::of_slot(slot.clone()),
            },
            None,
        ))
    })
}

/// What is wired into each rule of a system, by its UiNode.
type RuleWires = HashMap<UiNodePath, Vec<RuleWire>>;

/// A wire into a rule's input: the input's id, its path and the wire.
type RuleWire = (SlotId, SlotPath, Wire);

/// What is wired into each rule member of `system_nodes`, each a UiNode of a scene of `scenes`,
/// into `graph`: each a wire into one of its inputs - a function input the user wires nothing
/// into fed by the placement nested there, as a Brick placed as a scene is. Also the warnings of
/// what is nested, each named by its UiNode. A user error, naming its UiNode, on a wire into an
/// input it no longer declares, or that takes none.
fn wire_rules(
    system_nodes: &ParticleSystemUiNodes,
    graph: &mut HirGraph,
    scenes: &mut LoweredScenes,
) -> Result<(RuleWires, Vec<Error>)> {
    let compiled = system_nodes.parts.ui_graph;
    let mut rule_wires = HashMap::new();
    let mut warnings = Vec::new();
    for member in &system_nodes.members {
        if !matches!(member.kind, MemberKind::Rule(_)) {
            continue;
        }
        let scene = lowered_scene(scenes, member.id().enclosing())?;
        let located = at_member(compiled, member);
        let (wires, warned) = rule_wires_of(scene, member, graph).map_err(&located)?;
        warnings.extend(warned.into_iter().map(&located));
        rule_wires.insert(member.id().clone(), wires);
    }
    Ok((rule_wires, warnings))
}

/// What is wired into the rule `member`, a UiNode of the scene `scene` lowers ([`wire_rules`]).
fn rule_wires_of(
    scene: &mut SceneLowering,
    member: &Member,
    graph: &mut HirGraph,
) -> Result<(Vec<RuleWire>, Vec<Error>)> {
    let (_, reflected) = (member.rule())
        .internal_context("wiring the inputs of a member placing no rule")?
        .reflected()?;
    // Its entry's Brick, as a scene, where the project holds it: what tells a scene wired into one
    // of its function inputs to be passed as a function (a Keyframes, of its `t`). A rule is
    // reflected from its own source (`ParticleRules`), so a project holding no scene of its entry
    // still steps it - its inputs then read no function, and its defaults are not placed: the
    // placements nested in it are planned from its scene (`defaults_to_place`).
    // TODO(Particles) a scene of every rule's entry, the one place its interface is read from:
    // the `.ok()` then becomes an error.
    let reader = scene.readable_interface(member.index)?;
    // The functions placed into its inputs left unwired are nested in its placement.
    let (wired, warnings) = scene.feeds_into(graph, member.index, reader.as_deref())?;
    let entry = (scene.ui_node(member.index)?.kind.rule())
        .internal_context("a rule member of a UiNode placing no rule")?;
    if let Ok(entry) = scene.scenes.get(entry)
        && let Some(interface) = entry.interface().ready()
    {
        verify_functions_wired((interface, entry), &wired, reflected.dimension)?;
    }
    let mut wires = Vec::new();
    for (path, wire) in wired {
        // The reflection's, not the declaration's: their types in the system's dimension.
        let input = (reflected.inputs().iter())
            .find(|input| input.contract.id == path.slot && path.member.is_root())
            .ok_or_else(|| {
                user_error!("it has no input '{path}' a wire plugs into").fix(
                    "its file no longer declares that input: move the wire to another input, or remove it",
                )
            })?;
        if !input.contract.takes_a_wire() {
            return Err(
                refused_wire_into_value_only(&input.label(reflected.dimension))
                    .fix("remove the wire"),
            );
        }
        wires.push((input.contract.id.clone(), path, wire));
    }
    Ok((wires, warnings))
}

/// Lifts into `rule` each function `wires` wire into one of its value inputs, read at each
/// particle's position (`ParticleRuleInstance::lift_into`).
fn lift_wired_functions(
    rule: &mut ParticleRuleInstance,
    wires: Option<&Vec<RuleWire>>,
) -> Result<()> {
    for (slot, _, wire) in wires.into_iter().flatten() {
        let is_value = (rule.reflected.inputs().iter()).any(|input| {
            input.contract.id == *slot && RuleInputKind::of(input) == RuleInputKind::Value
        });
        if let (true, PinType::ValueFunction(wired)) = (is_value, wire.producer.pin_type()) {
            rule.lift_into(slot, wired.form)?;
        }
    }
    Ok(())
}

/// Connects `wires`, what is wired into the rule `member`, into the inputs on `system` of its
/// rule, which `system` knows by the member's id, through the conversions its wires chose. Also
/// the warnings of its wires.
fn connect_rule_inputs(
    member: &Member,
    wires: Vec<RuleWire>,
    graph: &mut HirGraph,
    system: &mut HirParticleSystem,
) -> Result<Vec<Error>> {
    let (_, reflected) = (member.rule())
        .internal_context("connecting the inputs of a member placing no rule")?
        .reflected()?;
    let mut warnings = Vec::new();
    for (slot, path, wire) in wires {
        let input = (reflected.inputs().iter())
            .find(|input| input.contract.id == slot)
            .with_internal_context(|| format!("a wire into no input `{slot}` of the rule"))?;
        let target = Target {
            pin_type: system.rule_input(member.id(), &slot)?.pin_type(),
            contract: Some(&input.contract),
            dimension: reflected.dimension,
            accepts: None,
            // A rule's inputs are baked at its host's footprint, never a size of its own.
            size_inputs: &[],
            // A rule is placed by the role of each output, never as a modifier: no subject of its
            // forwards an alpha.
            lifted_alpha: LiftedAlpha::Removed,
        };
        let (producer, _, warning) = converted_producer(graph, &wire, &target, &path)?;
        warnings.extend(warning);
        system.rule_input(member.id(), &slot)?.connect(producer)?;
    }
    Ok(warnings)
}

/// The renderer UiNode at `index` of the scene `scene` lowers into the graph, drawing
/// `particles`: its image, and its scene's warnings.
fn place_renderer(
    scene: &mut SceneLowering,
    index: UiNodeIndex,
    graph: &mut HirGraph,
    particles: OutputPin<TypedAtConstruction>,
) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
    let ui_node = scene.ui_node(index)?;
    let placed = (ui_node.kind.scene()).internal_context("a renderer places no scene")?;
    let interface = scene.scenes.get(placed)?.interface().ready_or_error()?;
    let (placed, warnings) =
        scene.place_scene(graph, index, Some(drawing(interface, particles)?))?;
    Ok((image_of(interface, &placed.outputs)?, warnings))
}

/// The renderer `renderer` the scene `scene` holds, drawing with it while it places none of its
/// own (`UiGraph::renderer`), into the graph, drawing `particles`: its image, and its scene's
/// warnings, each naming it.
fn place_implicit_renderer<'a>(
    scene: &mut SceneLowering<'a>,
    renderer: &'a Placement,
    graph: &mut HirGraph,
    particles: OutputPin<TypedAtConstruction>,
) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
    let interface = Arc::clone(renderer.scene(scene.scenes)?.interface().ready_or_error()?);
    let implicit = drawing(&interface, particles)?;
    let (outputs, warnings) =
        scene.place_off_canvas(graph, renderer, Some(implicit), BTreeMap::new())?;
    Ok((image_of(&interface, &outputs)?, warnings))
}

/// What feeds the Table input of a renderer of `interface` drawing `particles`.
fn drawing(
    interface: &Interface,
    particles: OutputPin<TypedAtConstruction>,
) -> Result<ImplicitInput<'_>> {
    let table =
        (interface.rendered_table_input()).internal_context("a renderer draws no particles")?;
    Ok(ImplicitInput {
        id: &table.contract.id,
        producer: particles,
    })
}

/// The image a renderer of `interface` gives, of its outputs `outputs`.
fn image_of(interface: &Interface, outputs: &OutputPins) -> Result<OutputPin<TypedAtConstruction>> {
    let (_, image) = function_of_a_position_2d_output(interface)
        .internal_context("a renderer outputs no image")?;
    outputs.output_pin_named(image.contract.id.as_str())
}

/// The light of `images`, renderers' images, added into one.
fn added_images(
    graph: &mut HirGraph,
    images: Vec<OutputPin<TypedAtConstruction>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut images = images.into_iter();
    let first = images.next().internal_context("no image to add")?;
    images.try_fold(first, |sum, image| {
        let mut added = HirAddedImages::new();
        added.a.connect(sum.try_typed::<DtyColorImage>()?);
        added.b.connect(image.try_typed::<DtyColorImage>()?);
        Ok(graph.add_node(added).into_output_pin())
    })
}
