//! A particle scene's UiGraph lowered (`ParticleScene`): its Rule UiNodes
//! and its population into one `DtnParticleSystem`, every UiNode they read
//! through the graph lowering, and its renderers fed the system's particle
//! Table, their input playing `Role::Particles` wired implicitly.

use super::place::bound_slots_of;
use super::wiring::{
    NodeWires, Target, ancestors, connect_and_plug, converted_producer, wires_into,
};
use super::{InputsFrom, UiGraph, UiNodeIndex, lower, node_at};
use crate::graph_scene::{inherited_roles, wired_type};
use crate::particle_scene::ParticleRules;
use crate::ui_node_kind::graph_ui_node_pin_id;
use crate::{UiNodeKind, sort_in_interface_order};
use compiler::BoundSlots;
use compiler::data_graph::{DataGraph, DataNode};
use compiler::image::flat_color_image;
use compiler::ir::DtnConstant;
use compiler::particles::{
    Dimension, DtnParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
};
use compiler::pin::{OutputPin, OutputPins, TypedAtConstruction, produced_slot_type};
use compiler::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_stored_reads};
use runtime::operations::prelude::DtyFrequency;
use runtime::{NodeId, ValueKey};
use scene_format::CallableScenes;
use slots::prelude::{ColorValue, FrequencyValue, Value};
use slots::{
    Accepts, EditingSpec, Encoding, FloatWidth, InputSlot, InputSlotContract, Interface,
    OutputSlot, Role, SimpleType, SlotId, SlotPath, SlotType, Table, TypeKind,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// The id of every particle scene's input of its minimum rate.
pub const MIN_RATE_INPUT: &str = "min_rate";

/// A particle scene, as its lowering reads it.
#[derive(Clone, Copy)]
pub(crate) struct ParticleSceneParts<'a> {
    pub ui_graph: &'a UiGraph,
    pub scenes: &'a CallableScenes,
    pub rules: &'a ParticleRules,
    pub dimension: Dimension,
}

/// Its UiNodes that make its particles: its rules, its population, its
/// renderers.
struct Makers {
    rules: Vec<UiNodeIndex>,
    population: Option<UiNodeIndex>,
    renderers: Vec<UiNodeIndex>,
}

impl Makers {
    fn of(parts: ParticleSceneParts) -> Result<Self> {
        let mut makers = Makers {
            rules: Vec::new(),
            population: None,
            renderers: Vec::new(),
        };
        for (index, node) in parts.ui_graph.nodes.iter().enumerate() {
            let index = UiNodeIndex(index);
            match &node.kind {
                UiNodeKind::Rule(_) => makers.rules.push(index),
                UiNodeKind::Population(_) => {
                    if makers.population.replace(index).is_some() {
                        return Err(user_error!(
                            "the particle scene has two 'Particles from Table' nodes"
                        )
                        .fix("delete one: its particles are the rows of one Table"));
                    }
                }
                UiNodeKind::Scene(call) => {
                    let draws_particles = (parts.scenes.interface(call.scene))
                        .is_some_and(|interface| particles_input(interface).is_some());
                    if draws_particles {
                        makers.renderers.push(index);
                    }
                }
                UiNodeKind::Input(_)
                | UiNodeKind::InheritedInput(_)
                | UiNodeKind::Output(_)
                | UiNodeKind::Value(_) => {}
            }
        }
        // TODO(Particles) several renderers, their images composed (additively,
        // then with weighted blended OIT, step 10).
        if makers.renderers.len() > 1 {
            return Err(
                user_error!("the particle scene draws with several renderers")
                    .fix("keep one: a particle scene draws with one renderer for now"),
            );
        }
        Ok(makers)
    }

    fn all(&self) -> Vec<UiNodeIndex> {
        (self
            .rules
            .iter()
            .chain(&self.population)
            .chain(&self.renderers))
        .copied()
        .collect()
    }
}

/// The input of a renderer's particles, playing `Role::Particles`.
fn particles_input(interface: &Interface) -> Option<&InputSlot> {
    (interface.inputs.iter()).find(|input| input.contract.role == Some(Role::Particles))
}

/// Its system, its population's Table `population`, unwired. A user error naming the UiNode of a
/// rule that does not load.
fn system(
    parts: ParticleSceneParts,
    makers: &Makers,
    population: Option<Table>,
) -> Result<DtnParticleSystem> {
    let mut rules = Vec::new();
    for &index in &makers.rules {
        let node = node_at(parts.ui_graph, index)?;
        let rule = (node.kind.rule())
            .and_then(|entry| parts.rules.get(&entry))
            .with_context(|| format!("the rule of the node '{}' is gone", node.instance_label))
            .fix("delete the node")?
            .clone()
            .map_err(|error| {
                error
                    .context(format!("the node '{}'", node.instance_label))
                    .attach(node.id)
            })?;
        rules.push(ParticleRuleInstance {
            id: node.id,
            rule: (*rule).clone(),
            // TODO(Particles) the `drive_<role>` toggles set off, once a compile-time input's
            // value reaches the lowering (step 7b).
            undriven: HashSet::new(),
        });
    }
    let population = match (makers.population, population) {
        (Some(index), Some(table)) => Some(ParticlePopulation {
            id: node_at(parts.ui_graph, index)?.id,
            table,
        }),
        (None, _) | (_, None) => None,
    };
    let mut system =
        DtnParticleSystem::new(parts.dimension, rules, population, MinRateFrom::Input)?;
    system.label = Some("particles".to_owned());
    Ok(system)
}

/// What a particle scene takes and gives: an input per Input UiNode, in
/// [`sort_in_interface_order`], then its minimum rate ([`MIN_RATE_INPUT`]),
/// then the inherited roles its system and the UiNodes its rules, its
/// population and its renderers read; its particle Table out (and for a
/// pool, the event of its finishing), and its renderer's image when it has
/// one. A user error on a scene whose system does not plan (rules in
/// conflict, a pool with no spawner).
pub(crate) fn particle_scene_interface(parts: ParticleSceneParts) -> Result<Interface> {
    let mut inputs: Vec<InputSlot> = Vec::new();
    for node in &parts.ui_graph.nodes {
        if let UiNodeKind::Input(input) = &node.kind {
            inputs.push(
                input
                    .interface_slot(node.input_default.as_ref())
                    .with_context(|| format!("the node '{}'", node.instance_label))?,
            );
        }
    }
    sort_in_interface_order(&mut inputs, |input| (input.label(), &input.contract.id));
    let makers = Makers::of(parts)?;
    let population = match makers.population {
        Some(index) => Some(population_table(wired_type(
            parts.ui_graph,
            parts.scenes,
            index,
            &|_: &SlotId| TypeKind::Color,
        ))?),
        None => None,
    };
    let system = system(parts, &makers, population)?;
    inputs.push(min_rate_slot(&system)?);
    let mut outputs = system.outputs().to_vec();
    if let Some(&renderer) = makers.renderers.first() {
        outputs.push(renderer_image(parts, renderer)?);
    }
    let mut roles = inherited_roles(parts.ui_graph, parts.scenes, &makers.all())?;
    for role in (system.input_pins().iter()).filter_map(|pin| pin.role()?.inherited().cloned()) {
        if !roles.contains(&role) {
            roles.push(role);
        }
    }
    roles.sort_by_key(|role| role.slot_id());
    inputs.extend(roles.into_iter().map(InputSlot::of_inherited_role));
    let interface = Interface {
        inputs,
        outputs,
        functions: Vec::new(),
    };
    interface
        .verify()
        .fix("delete one of them, and add it again")?;
    Ok(interface)
}

/// The Table `wired` is, of what is wired into a population. A user error on
/// nothing wired, or no Table.
fn population_table(wired: Option<SlotType>) -> Result<Table> {
    let wired = wired.ok_or_else(|| {
        user_error!("nothing is wired into 'Particles from Table'")
            .fix("wire a Table into it: its rows are the particles")
    })?;
    wired.as_table().ok_or_else(|| {
        user_error!("what is wired into 'Particles from Table' is a {wired}, not a Table")
            .fix("wire a Table into it: its rows are the particles")
    })
}

/// Its minimum rate: at least the highest its rules ask for, by default; with
/// none asking, 1 Hz, which is once a frame (the frame delta is capped at a
/// twentieth of a second).
fn min_rate_slot(system: &DtnParticleSystem) -> Result<InputSlot> {
    let default = (system.rules_min_rate().cloned()).unwrap_or(FrequencyValue(1.0));
    let mut slot = InputSlot::new(InputSlotContract::new(
        SlotId::new(MIN_RATE_INPUT)?,
        SimpleType::single(TypeKind::Frequency),
        Accepts::List(vec![Encoding::Frequency(FloatWidth::F64)]),
    ))
    .with_default(Value::Frequency(default), EditingSpec::default());
    slot.label = Some("Minimum rate".to_owned());
    slot.description = Some(
        "How often its particles step at least: each frame steps them as many times as it takes."
            .to_owned(),
    );
    Ok(slot)
}

/// The image output of the renderer at `index`.
fn renderer_image(parts: ParticleSceneParts, index: UiNodeIndex) -> Result<OutputSlot> {
    let node = node_at(parts.ui_graph, index)?;
    let scene = node
        .kind
        .scene()
        .internal_context("a renderer places no scene")?;
    let interface = parts.scenes.get(scene)?.interface()?;
    let mut image = (interface.outputs.iter())
        .find(|output| output.contract.slot_type().is_image())
        .with_context(|| format!("the renderer '{}' outputs no image", node.instance_label))
        .fix("draw the particles with a renderer outputting an image")?
        .clone();
    image.contract.id = SlotId::new("image")?;
    Ok(image)
}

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
    super::verify_reads_only_declared_roles(&lowered.graph, interface)?;
    Ok((lowered.graph, lowered.warnings))
}

/// The `DataGraph` showing a particle scene on its own, its Input UiNodes
/// and its minimum rate at their defaults: its renderer's image, or with
/// none, its particle Table.
pub fn build_particle_preview_graph(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    rules: &ParticleRules,
    dimension: Dimension,
) -> Result<(DataGraph, Vec<Error>)> {
    let parts = ParticleSceneParts {
        ui_graph,
        scenes,
        rules,
        dimension,
    };
    let interface = particle_scene_interface(parts)?;
    let min_rate = interface
        .input(MIN_RATE_INPUT)
        .and_then(|input| input.default.clone())
        .internal_context("a particle scene's minimum rate has a default")?;
    let Value::Frequency(min_rate) = min_rate else {
        return Err(utils::internal_error!(
            "a particle scene's minimum rate is no frequency"
        ));
    };
    let mut graph = DataGraph::new();
    let min_rate = graph.add_node(DtnConstant::new(min_rate));
    let mut lowered = lower_particles(parts, graph, &InputsFrom::Defaults, min_rate)?;
    let shown = (lowered.outputs.iter())
        .find(|(id, _)| id.as_str() == "image")
        .or_else(|| lowered.outputs.first())
        .map(|(_, producer)| producer.clone())
        .internal_context("a particle system outputs its Table")?;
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
    let ui_graph = parts.ui_graph;
    let makers = Makers::of(parts)?;
    let makers_of_particles = makers.all();
    let wanted: Vec<UiNodeIndex> = (ui_graph.connections.iter())
        .filter(|wire| makers_of_particles.contains(&wire.to))
        .map(|wire| wire.from)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let super::Lowered {
        mut graph,
        producers,
        mut warnings,
    } = lower(ui_graph, parts.scenes, &wanted, graph, inputs)?;
    let at_node = |index: UiNodeIndex| {
        move |error: Error| match node_at(ui_graph, index) {
            Ok(node) => error
                .context(format!("the node '{}'", node.instance_label))
                .attach(node.id),
            Err(_) => error.context("the node '?'"),
        }
    };

    let population = match makers.population {
        Some(index) => {
            let wires = wires_into(ui_graph, parts.scenes, &mut graph, &producers, index)
                .map_err(at_node(index))?;
            let wire = wires.get(&SlotPath::of_slot(graph_ui_node_pin_id()));
            let producer = wire.map(|wire| wire.producer.clone());
            let table = population_table(producer.as_ref().and_then(produced_slot_type))
                .map_err(at_node(index))?;
            Some((producer, table))
        }
        None => None,
    };
    let mut system = system(
        parts,
        &makers,
        population.as_ref().map(|(_, table)| table.clone()),
    )?;
    if let Some((Some(producer), _)) = population {
        system.population()?.connect(producer)?;
    }
    system.min_rate_input()?.connect(min_rate);
    for &index in &makers.rules {
        let warned = connect_rule_inputs(parts, &mut graph, &producers, &mut system, index)
            .map_err(at_node(index))?;
        warnings.extend(warned.into_iter().map(at_node(index)));
    }
    // Each value input of a rule nothing is wired into reads the entry of
    // the value store its UiNode's input is keyed by, as any UiNode's.
    let pin_names: Vec<String> = (system.input_pins().iter())
        .map(|pin| pin.name().to_owned())
        .collect();
    let owners: HashMap<String, (NodeId, SlotId)> = (pin_names.into_iter())
        .filter_map(|name| {
            let (rule, slot) = system.rule_of_input(&name)?;
            let owner = (rule, slot.clone());
            Some((name, owner))
        })
        .collect();
    plug_unwired_image_inputs_with(&mut graph, &mut system, |graph, _| {
        let size = graph.render_size();
        flat_color_image(graph, size, ColorValue::BLACK)
    })?;
    plug_unwired_value_inputs_with_stored_reads(&mut graph, &mut system, |pin| {
        let (node, slot) = owners.get(pin).with_internal_context(|| {
            format!("the particle system's input '{pin}' is no rule's")
        })?;
        Ok(ValueKey::UnwiredNodeInput {
            scene: ui_graph.scene,
            node: *node,
            slot: SlotPath::of_slot(slot.clone()),
        })
    })?;
    let system_outputs = graph.add_node(system);
    let particles = system_outputs.output_pin_named("particles")?;
    let mut outputs: Vec<(SlotId, OutputPin<TypedAtConstruction>)> = (system_outputs.iter())
        .map(|(name, producer)| Ok((SlotId::new(name)?, producer.clone())))
        .collect::<Result<_>>()?;
    if let Some(&renderer) = makers.renderers.first() {
        let (image, warned) = place_renderer(parts, &mut graph, &producers, renderer, particles)
            .map_err(at_node(renderer))?;
        warnings.extend(warned.into_iter().map(at_node(renderer)));
        outputs.push((SlotId::new("image")?, image));
    }
    Ok(LoweredParticles {
        graph,
        outputs,
        warnings,
    })
}

/// Connects what is wired into the rule UiNode at `index` into its value
/// inputs on `system`, through the conversions its wires chose. Also the
/// warnings of its wires.
fn connect_rule_inputs(
    parts: ParticleSceneParts,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    system: &mut DtnParticleSystem,
    index: UiNodeIndex,
) -> Result<Vec<Error>> {
    let node = node_at(parts.ui_graph, index)?;
    let rule = (node.kind.rule())
        .and_then(|entry| parts.rules.get(&entry)?.as_ref().ok())
        .internal_context("a rule placed in its system is gone")?;
    let mut warnings = Vec::new();
    for (path, wire) in wires_into(parts.ui_graph, parts.scenes, graph, producers, index)? {
        let input = (rule.inputs.iter())
            .find(|input| input.contract.id == path.slot && path.member.is_root())
            .filter(|input| !input.contract.compile_time)
            .ok_or_else(|| {
                user_error!("it has no input '{path}' a wire plugs into").fix(
                    "its file no longer declares that input: move the wire to another input, or remove it",
                )
            })?;
        let slot_type = input.contract.slot_type();
        let target = Target {
            slot_type: &slot_type,
            contract: Some(&input.contract),
            accepts: None,
        };
        let (producer, warning) = converted_producer(graph, &wire, &target, &path)?;
        warnings.extend(warning);
        system
            .rule_input(node.id, &input.contract.id)?
            .connect(producer)?;
    }
    Ok(warnings)
}

/// The renderer UiNode at `index` into the graph, drawing `particles`: its
/// image, and its scene's warnings.
fn place_renderer(
    parts: ParticleSceneParts,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    index: UiNodeIndex,
    particles: OutputPin<TypedAtConstruction>,
) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
    let ui_node = node_at(parts.ui_graph, index)?;
    let call = (ui_node.kind.as_scene_call()).internal_context("a renderer places no scene")?;
    let scene = parts.scenes.get(call.scene)?;
    let interface = scene.interface()?;
    let particles_id = particles_input(interface)
        .internal_context("a renderer draws no particles")?
        .contract
        .id
        .clone();
    let particles_type = particles
        .data_type()
        .as_slot()
        .cloned()
        .internal_context("a particle Table of no slot type")?;
    let wired = wires_into(parts.ui_graph, parts.scenes, graph, producers, index)?;
    if wired.keys().any(|path| path.slot == particles_id) {
        return Err(user_error!(
            "inside a particle scene, a renderer draws its particles: nothing is wired into '{particles_id}'"
        )
        .fix("remove the wire"));
    }
    let placement = interface.placement(|input| match *input == particles_id {
        true => Some(particles_type.clone()),
        false => produced_slot_type(&wired.get(&SlotPath::of_slot(input.clone()))?.producer),
    })?;
    let bound = bound_slots_of(parts.scenes, call, interface, &placement)?;
    let update_rate =
        (ui_node.update_rate).map(|rate| graph.add_node(DtnConstant::new(rate.clone())));
    let (mut node, warnings) = scene.place(&ui_node.instance_label, &bound, update_rate)?;
    node.placed_by = Some(ui_node.id);
    node.input_pin(particles_id.as_str())?.connect(particles)?;
    let composed: BTreeSet<SlotPath> = (ui_node.split_inputs.iter().cloned())
        .chain(wired.keys().flat_map(ancestors))
        .collect();
    let wiring = NodeWires {
        scene: parts.ui_graph.scene,
        node: ui_node.id,
        interface,
        wired: &wired,
        composed: &composed,
    };
    let mut warnings = warnings;
    warnings.extend(connect_and_plug(graph, &mut node, &wiring)?);
    let image_id = (interface.outputs.iter())
        .find(|output| output.contract.slot_type().is_image())
        .internal_context("a renderer outputs no image")?
        .contract
        .id
        .clone();
    let image = graph.add_node(node).output_pin_named(image_id.as_str())?;
    Ok((image, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BuiltInScene, ParticleRuleText, PopulationDeclaration, RuleCall, RuleId, SceneCall};
    use crate::{built_in_scenes, ui_graph::UiNode};
    use compiler::ir::UpdateRate;
    use glsl_utils::NAGA_STACK_SIZE;
    use scene_format::{CallableScene, SceneHashes, SceneId};
    use std::sync::Arc;
    use tasks::{Config, Tasks};

    const SCENE: SceneId = SceneId::from_raw(10);
    const SPRAY: RuleId = RuleId::from_raw(11);
    const SPRITES: SceneId = SceneId::from_raw(12);

    /// A spawner asking for at least 60 steps a second.
    const SPRAY_RULE: &str = r#"
```json5
{
    inputs: [{id: "speed", type: {kind: "Number"}, default: 1.5}],
    min_rate_hz: 60,
}
```

```wgsl
struct SpawnIn { element_id: u32 }
struct SpawnOut { velocity: Vec }
fn emit_count() -> u32 { return 2u; }
fn spawn(p: SpawnIn) -> SpawnOut { var up = Vec(); up.y = speed(); return SpawnOut(up); }
```
"#;

    fn rules() -> ParticleRules {
        let rule = ParticleRuleText {
            text: SPRAY_RULE.to_owned(),
        };
        ParticleRules::from([(SPRAY, Ok(Arc::new(rule.reflect().unwrap())))])
    }

    fn scenes() -> CallableScenes {
        let sprites: &BuiltInScene = (built_in_scenes().iter())
            .find(|scene| scene.id == "particles.sprites")
            .unwrap();
        let mut scenes = CallableScenes::new();
        scenes.insert_keeping_compiles(CallableScene::from_source(
            SPRITES,
            "sprites",
            SceneHashes::of_whole_source(0),
            sprites.source(),
        ));
        scenes
    }

    fn graph(nodes: Vec<UiNodeKind>) -> UiGraph {
        UiGraph {
            scene: SCENE,
            nodes: (nodes.into_iter().zip(1..))
                .map(|(kind, counter)| UiNode {
                    instance_label: format!("node {counter}"),
                    id: NodeId::new(0, counter),
                    kind,
                    update_rate: UpdateRate::EveryFrame,
                    split_inputs: BTreeSet::new(),
                    input_default: None,
                })
                .collect(),
            connections: Vec::new(),
        }
    }

    fn interface(ui_graph: &UiGraph) -> Result<Interface> {
        particle_scene_interface(ParticleSceneParts {
            ui_graph,
            scenes: &scenes(),
            rules: &rules(),
            dimension: Dimension::Two,
        })
    }

    /// A pool gives its Table and the event of its finishing, and takes its
    /// minimum rate, by default the highest its rules ask for.
    #[test]
    fn a_pool_takes_its_minimum_rate_defaulting_to_its_rules() {
        let interface =
            interface(&graph(vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })])).unwrap();
        let min_rate = interface.input(MIN_RATE_INPUT).unwrap();
        assert_eq!(
            min_rate.default,
            Some(Value::Frequency(FrequencyValue(60.0)))
        );
        let outputs: Vec<&str> = (interface.outputs.iter())
            .map(|output| output.contract.id.as_str())
            .collect();
        assert_eq!(outputs, ["particles", "finished"]);
    }

    /// A renderer inside draws the system's particles, wired by nobody, and
    /// its image is the scene's too; shown on its own, the scene shows it,
    /// and a rule's input left unwired reads the entry of its UiNode's.
    #[test]
    fn a_renderer_draws_the_particles_unwired_and_gives_its_image() {
        let ui_graph = graph(vec![
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(SPRITES)),
        ]);
        let interface = interface(&ui_graph).unwrap();
        assert!((interface.outputs.iter()).any(|output| output.contract.id.as_str() == "image"));

        let (graph, warnings) =
            build_particle_preview_graph(&ui_graph, &scenes(), &rules(), Dimension::Two).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let tasks = Tasks::new(Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..Config::default()
        })
        .unwrap();
        let compiled = tasks.run_and_wait("compile", |task| async move {
            compiler::compile_root(Box::new(graph), &task).await
        });
        tasks.shutdown();
        let (module, _) = compiled.unwrap();
        let read_from_the_rule = (module.stored_reads().unwrap().iter()).any(|read| {
            matches!(&read.key, ValueKey::UnwiredNodeInput { node, slot, .. }
                if *node == NodeId::new(0, 1) && slot.to_string() == "speed")
        });
        assert!(read_from_the_rule);
    }

    /// Its particles are the rows of one Table.
    #[test]
    fn two_populations_are_refused() {
        let population = || UiNodeKind::Population(PopulationDeclaration {});
        assert!(interface(&graph(vec![population(), population()])).is_err());
    }
}
