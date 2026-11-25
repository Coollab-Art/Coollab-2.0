use super::interface::{image_output, particle_scene_interface, particle_system, rule_inputs};
use super::role::renderer_table_input;
use super::system_ui_nodes::{Member, MemberKind, Pack, ParticleSystemUiNodes, at_member, at_pack};
use super::{IMAGE_OUTPUT, MIN_RATE_INPUT, PARTICLES_OUTPUT, ParticleSceneParts};
use crate::AuthoredSceneKind;
use crate::built_in::default_particle_renderer;
use crate::ui_graph::place::{ImplicitInput, PlacedIn, place_scene, wired_placement};
use crate::ui_graph::wiring::{
    NodeWires, Target, connect_and_plug, converted_producer, unwired_image, wires_into,
};
use crate::ui_graph::{InputsFrom, UiNodeIndex, lower, node_at};
use crate::ui_node_kind::graph_ui_node_pin_id;
use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use compiler::image::DtnAddedImages;
use compiler::ir::{DtnConstant, argument_pin};
use compiler::particles::DtnParticleSystem;
use compiler::pin::{
    InputPin, InputPinGroup, InputPinView, IntoOutputPin, OutputPin, OutputPins,
    TypedAtConstruction,
};
use compiler::plug_unwired_value_inputs_with_stored_reads;
use compiler::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_constants};
use runtime::operations::prelude::{DtyColorImage, DtyFrequency};
use runtime::{NodeId, UiNodePath, ValueKey};
use slots::prelude::Value;
use slots::{Interface, SlotId, SlotPath, refused_wire_into_value_only};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use utils::{Error, OptionExt, Result, internal_error, unsupported_error, user_error};

/// What lowering a particle scene built: the graph, each output by id, and
/// the warnings of its UiNodes' scenes and wires.
struct LoweredParticles {
    graph: DataGraph,
    outputs: Vec<(SlotId, OutputPin<TypedAtConstruction>)>,
    warnings: Vec<Error>,
}

/// The `DataGraph` of a particle scene of `interface` (its
/// `particle_scene_interface`), for `bound`: a parameter per input, in
/// order; its outputs as `interface` lists them.
pub(crate) fn build_particle_scene_graph(
    parts: ParticleSceneParts,
    interface: &Interface,
    bound: &BoundSlots,
) -> Result<(DataGraph, Vec<Error>)> {
    let mut graph = DataGraph::new();
    let (parameters, _) = graph.declare_parameters(&interface.inputs, &bound.types)?;
    let mut parameters: BTreeMap<SlotId, OutputPin<TypedAtConstruction>> = interface
        .positional_inputs()
        .map(|input| input.contract.id.clone())
        .zip(parameters)
        .collect();
    let min_rate = parameters
        .remove(&SlotId::new(MIN_RATE_INPUT)?)
        .internal_context("a particle scene's parameters hold its minimum rate")?
        .try_typed::<DtyFrequency>()?;
    let mut lowered = lower_particles(parts, graph, &InputsFrom::Parameters(parameters), min_rate)?;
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

/// The `DataGraph` showing a particle scene on its own, its Input UiNodes
/// and its minimum rate at their defaults: its renderers' images, added.
pub fn build_particle_preview_graph(parts: ParticleSceneParts) -> Result<(DataGraph, Vec<Error>)> {
    let interface = particle_scene_interface(&ParticleSystemUiNodes::of(parts))?;
    let min_rate = interface
        .input(MIN_RATE_INPUT)
        .and_then(|input| input.default.clone())
        .internal_context("a particle scene's minimum rate has a default")?;
    let Value::Frequency(min_rate) = min_rate else {
        return Err(internal_error!(
            "a particle scene's minimum rate is no frequency"
        ));
    };
    let mut graph = DataGraph::new();
    let min_rate = graph.add_node(DtnConstant::new(min_rate));
    let mut lowered = lower_particles(parts, graph, &InputsFrom::Defaults, min_rate)?;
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
    graph: DataGraph,
    inputs: &InputsFrom,
    min_rate: OutputPin<DtyFrequency>,
) -> Result<LoweredParticles> {
    let compiled = parts.ui_graph;
    let system_nodes = ParticleSystemUiNodes::of(parts);
    system_nodes.verify()?;
    let mut system = particle_system(parts, &system_nodes)?;
    system.min_rate_input()?.connect(min_rate);
    let (mut graph, producers, mut warnings) = lower_scenes(&system_nodes, graph, inputs)?;
    warnings.extend(connect_members(
        &system_nodes,
        &mut graph,
        &producers,
        &mut system,
    )?);
    plug_unwired_rule_inputs(&system_nodes, &mut graph, &mut system)?;
    for (spawner, warning) in system.left_out_columns() {
        let member = (system_nodes.member(&spawner))
            .with_internal_context(|| format!("the Table spawner {spawner} is no member"))?;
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
        &producers,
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
fn renderers_image(
    system_nodes: &ParticleSystemUiNodes,
    graph: &mut DataGraph,
    producers: &ProducersByScene,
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
        let producers = producers_of(producers, member.id().enclosing())?;
        let located = at_member(compiled, member);
        let (image, warned) =
            place_renderer(member, graph, producers, drawn_particles).map_err(&located)?;
        warnings.extend(warned.into_iter().map(&located));
        images.push(image);
    }
    let image = if images.is_empty() {
        place_implicit_renderer(graph, particles)?
    } else {
        added_images(graph, images)?
    };
    Ok((image, warnings))
}

/// What lowering the UiNodes of each scene of a system built: their outputs, by the pack UiNodes
/// inlining their scene (none for the scene compiled).
type ProducersByScene = HashMap<Vec<NodeId>, HashMap<UiNodeIndex, OutputPins>>;

/// What lowering the scene inlined by the pack UiNodes `path` built.
fn producers_of<'p>(
    producers: &'p ProducersByScene,
    path: &[NodeId],
) -> Result<&'p HashMap<UiNodeIndex, OutputPins>> {
    producers
        .get(path)
        .internal_context("a scene of a particle system not lowered")
}

/// The UiNodes the system of `system_nodes` reads, of each of its scenes, into `graph`: those of
/// the scene compiled, its Input UiNodes giving what `inputs` says, then each pack's, its Input
/// UiNodes giving what is wired into the pack. Also their warnings, each a pack's named by the
/// pack.
fn lower_scenes(
    system_nodes: &ParticleSystemUiNodes,
    graph: DataGraph,
    inputs: &InputsFrom,
) -> Result<(DataGraph, ProducersByScene, Vec<Error>)> {
    let compiled = system_nodes.parts.ui_graph;
    let (mut graph, built, mut warnings) =
        lower_scene(system_nodes, system_nodes.parts, &[], graph, inputs)?;
    let mut producers = ProducersByScene::from([(Vec::new(), built)]);
    for pack in &system_nodes.packs {
        let located = at_pack(compiled, pack);
        let (parameters, warned) = pack_parameters(
            pack,
            &mut graph,
            producers_of(&producers, pack.host_path())?,
        )
        .map_err(&located)?;
        warnings.extend(warned.into_iter().map(&located));
        let (lowered, built, warned) = lower_scene(
            system_nodes,
            pack.scene.parts(),
            &pack.path,
            graph,
            &InputsFrom::Parameters(parameters),
        )
        .map_err(&located)?;
        graph = lowered;
        warnings.extend(warned.into_iter().map(&located));
        producers.insert(pack.path.clone(), built);
    }
    Ok((graph, producers, warnings))
}

/// The UiNodes of `parts`, inlined by the pack UiNodes `path`, that the system of `system_nodes`
/// reads into `graph`, its Input UiNodes giving what `inputs` says: what each built, and their
/// warnings.
fn lower_scene(
    system_nodes: &ParticleSystemUiNodes,
    parts: ParticleSceneParts,
    path: &[NodeId],
    graph: DataGraph,
    inputs: &InputsFrom,
) -> Result<(DataGraph, HashMap<UiNodeIndex, OutputPins>, Vec<Error>)> {
    let read: HashSet<UiNodeIndex> = system_nodes.ui_nodes_read(path).into_iter().collect();
    let wanted: Vec<UiNodeIndex> = (parts.ui_graph.connections.iter())
        .filter(|wire| read.contains(&wire.to))
        .map(|wire| wire.from)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let crate::ui_graph::Lowered {
        graph,
        producers,
        warnings,
    } = lower(
        parts.ui_graph,
        parts.scenes,
        PlacedIn {
            kind: AuthoredSceneKind::Particles,
            packs: path,
        },
        &wanted,
        graph,
        inputs,
    )?;
    Ok((graph, producers, warnings))
}

/// What is wired into the members of `system_nodes` - its population, its Table spawners and its
/// rules - into `system`'s inputs, each from what lowering its scene built. Also the warnings of
/// their wires, each named by its UiNode.
fn connect_members(
    system_nodes: &ParticleSystemUiNodes,
    graph: &mut DataGraph,
    producers: &ProducersByScene,
    system: &mut DtnParticleSystem,
) -> Result<Vec<Error>> {
    let compiled = system_nodes.parts.ui_graph;
    let mut warnings = Vec::new();
    for member in &system_nodes.members {
        let producers = producers_of(producers, member.id().enclosing())?;
        let located = at_member(compiled, member);
        let (parts, index) = (member.parts, member.index);
        let table_wired_into = |graph: &mut DataGraph| -> Result<OutputPin<TypedAtConstruction>> {
            let wires = wires_into(parts.ui_graph, parts.scenes, graph, producers, index)
                .map_err(&located)?;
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
            MemberKind::Rule(instance) => {
                let warned =
                    connect_rule_inputs(parts, graph, producers, system, index, &instance.id)
                        .map_err(&located)?;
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
/// into the pack's input of that id - its members split, as a scene placed in a graph composes
/// them - else what is set on it, as any UiNode's unwired input (an image transparent). Also the
/// warnings of its wires.
fn pack_parameters(
    pack: &Pack,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
) -> Result<(PackParameters, Vec<Error>)> {
    let (host, pins) = (pack.host, pack.pins);
    let node = node_at(host.ui_graph, pack.ui_node)?;
    let (wired, placement) = wired_placement(
        host.ui_graph,
        host.scenes,
        graph,
        producers,
        pack.ui_node,
        pins,
        None,
    )?;
    if let Some(input) = placement.rows_read.keys().next() {
        return Err(unsupported_error!(
            "a pack reading the rows of what is wired into '{input}' one at a time"
        )
        .fix("wire one value into it"));
    }
    // The pins of its scene's run-time inputs, connected as a scene placed in a graph has its
    // inputs connected, then read by its Input UiNodes.
    let mut arguments: Vec<InputPin<TypedAtConstruction>> = (pins.inputs.iter())
        .filter(|input| !input.contract.compile_time)
        .map(|input| argument_pin(input, &placement.bound_types))
        .collect::<Result<_>>()?;
    let wiring = NodeWires::new(host.ui_graph.scene, node, pins, &wired);
    let warnings = connect_and_plug(graph, &mut arguments, &wiring)?;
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

/// Plugs each input of `system`'s rules nothing is wired into: an image
/// transparent at the render size, a value with the entry of the value store its
/// UiNode's input is keyed by, as any UiNode's - a pack's rule's, in the scene the
/// pack places.
fn plug_unwired_rule_inputs(
    system_nodes: &ParticleSystemUiNodes,
    graph: &mut DataGraph,
    system: &mut DtnParticleSystem,
) -> Result<()> {
    let owners: HashMap<String, (UiNodePath, SlotId)> = (system.input_pins().iter())
        .filter_map(|pin| {
            let (rule, slot) = system.rule_of_input(pin.name())?;
            Some((pin.name().to_owned(), (rule.clone(), slot.clone())))
        })
        .collect();
    plug_unwired_image_inputs_with(graph, system, |graph, _| unwired_image(graph))?;
    plug_unwired_value_inputs_with_stored_reads(graph, system, |pin| {
        let (rule, slot) = owners.get(pin).with_internal_context(|| {
            format!("the particle system's input '{pin}' is no rule's")
        })?;
        let member = (system_nodes.member(rule))
            .with_internal_context(|| format!("the rule {rule} is no member"))?;
        Ok(ValueKey::UnwiredNodeInput {
            scene: member.parts.ui_graph.scene,
            node: rule.own(),
            slot: SlotPath::of_slot(slot.clone()),
        })
    })
}

/// Connects what is wired into the rule UiNode at `index` into the value
/// inputs on `system` of its rule, which `system` knows by `rule`, through the
/// conversions its wires chose. Also the warnings of its wires.
fn connect_rule_inputs(
    parts: ParticleSceneParts,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    system: &mut DtnParticleSystem,
    index: UiNodeIndex,
    rule: &UiNodePath,
) -> Result<Vec<Error>> {
    let node = node_at(parts.ui_graph, index)?;
    let reflected = (node.kind.rule())
        .and_then(|entry| parts.rules.get(&entry)?.as_ref().ok())
        .internal_context("a rule placed in its system is gone")?;
    let mut warnings = Vec::new();
    for (path, wire) in wires_into(parts.ui_graph, parts.scenes, graph, producers, index)? {
        let input = (rule_inputs(reflected, node, parts.dimension)?.iter())
            .find(|input| input.contract.id == path.slot && path.member.is_root())
            .ok_or_else(|| {
                user_error!("it has no input '{path}' a wire plugs into").fix(
                    "its file no longer declares that input: move the wire to another input, or remove it",
                )
            })?;
        if !input.contract.takes_a_wire() {
            return Err(refused_wire_into_value_only(input.label()).fix("remove the wire"));
        }
        let slot_type = input.contract.slot_type();
        let target = Target {
            slot_type: &slot_type,
            contract: Some(&input.contract),
            accepts: None,
        };
        let (producer, warning) = converted_producer(graph, &wire, &target, &path)?;
        warnings.extend(warning);
        system
            .rule_input(rule, &input.contract.id)?
            .connect(producer)?;
    }
    Ok(warnings)
}

/// The renderer `member` into the graph, drawing `particles`: its image, and its scene's
/// warnings.
fn place_renderer(
    member: &Member,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    particles: OutputPin<TypedAtConstruction>,
) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
    let (parts, index) = (member.parts, member.index);
    let ui_node = node_at(parts.ui_graph, index)?;
    let call = (ui_node.kind.as_scene_call()).internal_context("a renderer places no scene")?;
    let interface = parts.scenes.get(call.scene)?.interface()?;
    let particles_id = &renderer_table_input(interface)
        .internal_context("a renderer draws no particles")?
        .contract
        .id;
    let implicit = ImplicitInput {
        id: particles_id,
        producer: particles,
    };
    let placed_in = PlacedIn {
        kind: AuthoredSceneKind::Particles,
        packs: member.id().enclosing(),
    };
    let (outputs, warnings) = place_scene(
        parts.ui_graph,
        parts.scenes,
        graph,
        producers,
        index,
        placed_in,
        Some(implicit),
    )?;
    let (_, image) = image_output(interface).internal_context("a renderer outputs no image")?;
    Ok((
        outputs.output_pin_named(image.contract.id.as_str())?,
        warnings,
    ))
}

/// The light of `images`, renderers' images, added into one.
fn added_images(
    graph: &mut DataGraph,
    images: Vec<OutputPin<TypedAtConstruction>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut images = images.into_iter();
    let first = images.next().internal_context("no image to add")?;
    images.try_fold(first, |sum, image| {
        let mut added = DtnAddedImages::new();
        added.a.connect(sum.try_typed::<DtyColorImage>()?);
        added.b.connect(image.try_typed::<DtyColorImage>()?);
        Ok(graph.add_node(added).into_output_pin())
    })
}

/// [`default_particle_renderer`] into the graph at all its defaults, drawing
/// `particles`: its image.
fn place_implicit_renderer(
    graph: &mut DataGraph,
    particles: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let renderer = default_particle_renderer();
    let interface = renderer.interface()?;
    let particles_id = &renderer_table_input(&interface)
        .internal_context("a renderer draws no particles")?
        .contract
        .id;
    let particles_type = particles.data_type().as_slot().cloned();
    let placement = interface.placement(|input| {
        if input == particles_id {
            particles_type.clone()
        } else {
            None
        }
    })?;
    // Its render size, playing an inherited role, it asks its graph for.
    let mut node = renderer.data_node(&BoundSlots::of_types(placement.bound_types))?;
    node.input_pin(particles_id.as_str())?.connect(particles)?;
    // Nothing edits them: each other input is its default, a constant.
    plug_unwired_value_inputs_with_constants(graph, &mut *node)?;
    let (index, _) = image_output(&interface).internal_context("a renderer outputs no image")?;
    graph.add_erased_node(node).at(index)
}
