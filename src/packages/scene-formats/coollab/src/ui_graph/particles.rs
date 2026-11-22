//! A particle scene's UiGraph lowered (`ParticleScene`): its Rule UiNodes,
//! its population and its Table spawners into one `DtnParticleSystem`,
//! every UiNode they read through the graph lowering, and its renderers fed
//! the system's particle Table - or a filtered renderer, its Table of the
//! particles passing its filter - their renderer input left unwired and
//! filled implicitly, their images added; or with no renderer placed, the
//! sprite renderer at its defaults, which no UiNode places.

use super::place::bound_slots_of;
use super::wiring::{
    NodeWires, Target, ancestors, connect_and_plug, converted_producer, wires_into,
};
use super::{InputsFrom, UiGraph, UiNode, UiNodeIndex, lower, node_at, upstream_of};
use crate::built_in::default_particle_renderer;
use crate::graph_scene::{inherited_roles, wired_type};
use crate::particle_scene::ParticleRules;
use crate::ui_node_kind::graph_ui_node_pin_id;
use crate::{RuleId, TableUse, UiNodeKind, sort_in_interface_order};
use compiler::BoundSlots;
use compiler::data_graph::{DataGraph, DataNode};
use compiler::image::{ADDED_LIGHT_ENCODING, DtnAddedImages, flat_color_image};
use compiler::ir::DtnConstant;
use compiler::particles::{
    AttributeKey, Conflict, Dimension, DtnParticleSystem, MinRateFrom, ParticleFilter,
    ParticlePopulation, ParticleRuleInstance, ParticleSources, ParticleTableSpawner, ReflectedRule,
    StageKind, Writer, drive_toggle_id, highest_min_rate,
};
use compiler::pin::{
    IntoOutputPin, OutputPin, OutputPins, TypedAtConstruction, produced_slot_type,
};
use compiler::{
    plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_constants,
    plug_unwired_value_inputs_with_stored_reads,
};
use runtime::operations::prelude::{DtyColorImage, DtyFrequency};
use runtime::{NodeId, ValueKey};
use scene_format::CallableScenes;
use slots::prelude::{BoolValue, ColorValue, FrequencyValue, Value};
use slots::{
    Accepts, Archetype, ArchetypePart, Domain, EditingSpec, ElementRole, Encoding, FloatWidth,
    InheritedRole, InputSlot, InputSlotContract, Interface, OutputContent, OutputSlot, Produces,
    Shape, SimpleType, SlotId, SlotPath, SlotType, Table, TypeKind, refused_wire_into_value_only,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use strum::IntoEnumIterator;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// The id of every particle scene's input of its minimum rate.
// TODO(Particles) its value overridden in the particle scene's own preview, and mapped to MIDI
// there: an implicit input has no Input UiNode to set or map it on, so only a graph placing the
// scene sets it.
pub const MIN_RATE_INPUT: &str = "min_rate";

/// The id of a particle scene's output of its renderers' images, added, which
/// every particle scene gives: it costs nothing while unread, since a call
/// runs only what the outputs read need.
const IMAGE_OUTPUT: &str = "image";

/// The id of a particle system's output of its particle Table.
const PARTICLES_OUTPUT: &str = "particles";

/// A particle scene, as its lowering reads it.
#[derive(Clone, Copy)]
pub(crate) struct ParticleSceneParts<'a> {
    pub ui_graph: &'a UiGraph,
    pub scenes: &'a CallableScenes,
    pub rules: &'a ParticleRules,
    pub dimension: Dimension,
}

/// The one answer to which of its UiNodes form its system, the enabled
/// ones: its rules, each instanced, its populations and its Table spawners,
/// each with its Table, and its renderers - and what keeps a UiNode out of
/// it, naming that UiNode. Its lowering refuses on the first error; its conflicts'
/// resolution and its hints read what is left.
pub(super) struct ParticleSystemUiNodes {
    pub rules: Vec<(UiNodeIndex, ParticleRuleInstance)>,
    /// At most one plans: two are a conflict (`Conflict::TwoPopulations`).
    /// A Table of no column when what is wired into one is not a Table (its error is in
    /// `errors`).
    pub populations: Vec<(UiNodeIndex, ParticlePopulation)>,
    /// A Table of no column when what is wired into one is not a Table (its error is in
    /// `errors`).
    pub table_spawners: Vec<(UiNodeIndex, ParticleTableSpawner)>,
    pub renderers: Vec<UiNodeIndex>,
    /// The renderers among them drawing some particles alone, each with its
    /// filter: the n-th draws its system's n-th drawn Table
    /// (`DtnParticleSystem::drawn_output`).
    pub filtered_renderers: Vec<(UiNodeIndex, ParticleFilter)>,
    /// A rule that does not load or compile in the scene's dimension, a
    /// population or a Table spawner of no Table, a filter's condition that
    /// does not compile.
    pub errors: Vec<Error>,
}

impl ParticleSystemUiNodes {
    pub fn of(parts: ParticleSceneParts) -> Self {
        let mut system = ParticleSystemUiNodes {
            rules: Vec::new(),
            populations: Vec::new(),
            table_spawners: Vec::new(),
            renderers: Vec::new(),
            filtered_renderers: Vec::new(),
            errors: Vec::new(),
        };
        for (index, node) in parts.ui_graph.nodes.iter().enumerate() {
            let index = UiNodeIndex(index);
            match &node.kind {
                // Left out, kept with its wiring.
                UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) if !node.enabled => {}
                UiNodeKind::Rule(call) => match rule_instance(parts, node, call.entry) {
                    Ok(instance) => system.rules.push((index, instance)),
                    Err(error) => system.errors.push(error),
                },
                UiNodeKind::TableOfParticles(declaration) => {
                    let table_use = declaration.table_use;
                    let wired =
                        wired_type(parts.ui_graph, parts.scenes, index, &|_| TypeKind::Color);
                    // Of no column without a Table: still a population or a
                    // spawner, which its conflicts count.
                    let table = particle_table(table_use.name(), wired)
                        .map_err(at_node(node))
                        .or_else(|error| {
                            system.errors.push(error);
                            Table::new(Vec::new(), Vec::new())
                        });
                    let table = match table {
                        Ok(table) => table,
                        Err(error) => {
                            system.errors.push(error);
                            continue;
                        }
                    };
                    match table_use {
                        TableUse::Population => system
                            .populations
                            .push((index, ParticlePopulation { id: node.id, table })),
                        TableUse::Spawner => system
                            .table_spawners
                            .push((index, ParticleTableSpawner { id: node.id, table })),
                    }
                }
                UiNodeKind::Scene(call) => {
                    if draws_particles(parts.ui_graph, parts.scenes, index, call.scene) {
                        system.renderers.push(index);
                        if !node.filter.lets_every_particle_pass() {
                            system.filtered_renderers.push((index, node.filter.clone()));
                        }
                    }
                }
                UiNodeKind::Input(_)
                | UiNodeKind::InheritedInput(_)
                | UiNodeKind::Output(_)
                | UiNodeKind::Value(_) => {}
            }
        }
        system.leave_out_uncompilable_filters(parts);
        system
    }

    /// Leaves out each rule and renderer whose filter's condition does not compile over the
    /// roles and the columns its Table spawners copy into their particles, its error kept.
    fn leave_out_uncompilable_filters(&mut self, parts: ParticleSceneParts) {
        // A Table whose column does not hold its role copies none: the system refuses it, with
        // the Table's own error, which a filter naming one of its columns would only hide.
        let Ok(columns) = DtnParticleSystem::copied_columns(parts.dimension, &self.sources())
        else {
            return;
        };
        let mut errors = Vec::new();
        let mut verify = |index: UiNodeIndex, filter: &ParticleFilter| {
            let verified = filter.verify(&columns, parts.dimension);
            match (verified, parts.ui_graph.nodes.get(index.0)) {
                (Ok(()), _) => true,
                (Err(error), Some(node)) => {
                    errors.push(at_node(node)(error));
                    false
                }
                (Err(error), None) => {
                    errors.push(error);
                    false
                }
            }
        };
        self.rules
            .retain(|(index, instance)| verify(*index, &instance.filter));
        self.filtered_renderers
            .retain(|(index, filter)| verify(*index, filter));
        self.errors.extend(errors);
    }

    /// Itself, unless something kept a UiNode out: the first such error.
    fn verified(mut self) -> Result<Self> {
        match self.errors.is_empty() {
            true => Ok(self),
            false => Err(self.errors.remove(0)),
        }
    }

    /// What draws its particles: the renderers placed in it, each with the
    /// index of the drawn Table it draws when it draws some particles alone,
    /// else the sprite renderer at its defaults.
    // TODO(Particles) the renderers a pack brings with "include renderers" count as placed, and a
    // pack's own implicit renderer never comes along into its host: the host draws with its
    // default only when neither it nor any of its packs places a renderer.
    fn renderer(&self) -> Renderer {
        if self.renderers.is_empty() {
            return Renderer::Implicit;
        }
        Renderer::Placed(
            (self.renderers.iter())
                .map(|index| PlacedRenderer {
                    ui_node: *index,
                    drawn_table: (self.filtered_renderers.iter())
                        .position(|(filtered, _)| filtered == index),
                })
                .collect(),
        )
    }

    /// What makes its system's particles, and steps them.
    pub fn sources(&self) -> ParticleSources {
        ParticleSources {
            rules: (self.rules.iter())
                .map(|(_, instance)| instance.clone())
                .collect(),
            populations: (self.populations.iter())
                .map(|(_, population)| population.clone())
                .collect(),
            table_spawners: (self.table_spawners.iter())
                .map(|(_, spawner)| spawner.clone())
                .collect(),
            renderer_filters: (self.filtered_renderers.iter())
                .map(|(_, filter)| filter.clone())
                .collect(),
        }
    }

    fn all(&self) -> Vec<UiNodeIndex> {
        (self.rules.iter().map(|(index, _)| *index))
            .chain(self.populations.iter().map(|(index, _)| *index))
            .chain(self.table_spawners.iter().map(|(index, _)| *index))
            .chain(self.renderers.iter().copied())
            .collect()
    }
}

/// What draws a particle scene's particles (`ParticleSystemUiNodes::renderer`).
enum Renderer {
    /// The renderer UiNodes placed, all drawing into the scene's one image, in
    /// no order.
    // TODO(Particles) alpha blending composed in any order, once step 11's forward pass brings
    // order-independent transparency: the images' light is added, which only additive renderers
    // draw, and their alphas combine as coverage (`DtnAddedImages`).
    Placed(Vec<PlacedRenderer>),
    /// No UiNode: [`default_particle_renderer`] at all its defaults.
    Implicit,
}

/// A renderer UiNode placed in a particle scene.
struct PlacedRenderer {
    ui_node: UiNodeIndex,
    /// The index of the drawn Table it draws (`DtnParticleSystem::drawn_output`); `None` drawing
    /// every particle.
    drawn_table: Option<usize>,
}

/// The instance of the rule `entry` that `node` places, with its toggles: a
/// user error naming the UiNode when the rule does not load, or does not
/// compile in the scene's dimension. Its filter is verified apart, once the
/// columns its condition may read are known (`leave_out_uncompilable_filters`).
fn rule_instance(
    parts: ParticleSceneParts,
    node: &UiNode,
    entry: RuleId,
) -> Result<ParticleRuleInstance> {
    let rule = (parts.rules.get(&entry))
        .ok_or_else(|| {
            user_error!("the rule of the node '{}' is gone", node.instance_label)
                .fix("delete the node")
                .attach(node.id)
        })?
        .clone()
        .map_err(at_node(node))?;
    rule_inputs(&rule, node, parts.dimension)?;
    Ok(ParticleRuleInstance {
        id: node.id,
        undriven: undriven_roles(&rule, node, parts.dimension),
        filter: node.filter.clone(),
        rule,
    })
}

/// The roles whose `drive_<role>` toggle `node`, placing `rule`, has off.
fn undriven_roles(
    rule: &ReflectedRule,
    node: &UiNode,
    dimension: Dimension,
) -> HashSet<ElementRole> {
    let inputs = rule.inputs(dimension).unwrap_or_default();
    let is_off = |role: ElementRole| {
        let id = drive_toggle_id(role);
        let Some(toggle) = inputs.iter().find(|input| input.contract.id == id) else {
            return false;
        };
        let value = node
            .compile_time_values
            .get(&id)
            .or(toggle.default.as_ref());
        matches!(value, Some(Value::Bool(BoolValue(false))))
    };
    ElementRole::iter().filter(|role| is_off(*role)).collect()
}

/// Whether the UiNode at `index` of a particle scene's `ui_graph`, running
/// `scene`, draws the scene's particles: a renderer of a Table whose input
/// of it no wire feeds. A wired one is an ordinary UiNode, drawing what is
/// wired. See `281-Renderer Archetype.md`.
fn draws_particles(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    index: UiNodeIndex,
    scene: scene_format::SceneId,
) -> bool {
    let Some(table) = scenes
        .interface(scene)
        .and_then(|interface| renderer_table_input(interface))
    else {
        return false;
    };
    !(ui_graph.connections.iter())
        .any(|wire| wire.to == index && wire.to_input.slot == table.contract.id)
}

/// The input of a Renderer playing its `RendererInput`, when it takes a
/// Bundle (a Table). Inside a particle scene, while no wire feeds it, the
/// scene fills it with its particles.
pub fn renderer_table_input(interface: &Interface) -> Option<&InputSlot> {
    if interface.archetype() != Some(Archetype::Renderer) {
        return None;
    }
    (interface.input_playing(ArchetypePart::RendererInput))
        .filter(|input| matches!(input.contract.slot_type(), SlotType::Bundle { .. }))
}

/// Whether the UiNode at `index` of a particle scene's `ui_graph` shows only
/// with the whole scene: a rule or a Table of particles, which have no
/// output, a renderer, drawing the system's particles, or a UiNode reading
/// one.
pub fn shows_only_with_its_particle_scene(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    index: UiNodeIndex,
) -> bool {
    let Ok(upstream) = upstream_of(ui_graph, &[index]) else {
        return false; // A cycle, which the preview of the UiNode reports.
    };
    (upstream
        .iter()
        .filter_map(|index| Some((*index, ui_graph.nodes.get(index.0)?))))
    .any(|(index, node)| match &node.kind {
        UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) => true,
        UiNodeKind::Scene(call) => draws_particles(ui_graph, scenes, index, call.scene),
        UiNodeKind::Input(_)
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::Value(_) => false,
    })
}

/// The UiNodes of the particle scene `ui_graph` a filter may name as its
/// sources (`ParticleFilter::sources`), enabled or not: its Tables of
/// particles and its spawner rules.
pub fn particle_sources(ui_graph: &UiGraph, rules: &ParticleRules) -> Vec<NodeId> {
    (ui_graph.nodes.iter())
        .filter(|node| match &node.kind {
            UiNodeKind::TableOfParticles(_) => true,
            UiNodeKind::Rule(call) => spawns(rules, call.entry),
            UiNodeKind::Scene(_)
            | UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_) => false,
        })
        .map(|node| node.id)
        .collect()
}

/// Whether a UiNode of `kind`, in a particle scene of `rules` placing
/// `scenes`, takes a filter: a rule spawning nothing - a spawner has no
/// particle to test yet - or a renderer of particles, which draws only the
/// particles passing it while it draws the scene's.
pub fn takes_a_filter(kind: &UiNodeKind, scenes: &CallableScenes, rules: &ParticleRules) -> bool {
    match kind {
        UiNodeKind::Rule(call) => !spawns(rules, call.entry),
        UiNodeKind::Scene(call) => (scenes.interface(call.scene))
            .and_then(|interface| renderer_table_input(interface))
            .is_some(),
        UiNodeKind::TableOfParticles(_)
        | UiNodeKind::Input(_)
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::Value(_) => false,
    }
}

/// Whether the rule `entry` of `rules` is a spawner; not for one that does
/// not load.
fn spawns(rules: &ParticleRules, entry: RuleId) -> bool {
    (rules.get(&entry))
        .and_then(|rule| rule.as_ref().ok())
        .is_some_and(|rule| rule.stage(StageKind::EmitCount).is_some())
}

/// Whether a particle scene of UiNodes of `kinds` makes no particles yet: no
/// rule and no Table of particles, a scene being built, which gives nothing
/// to show.
pub fn makes_no_particles<'a>(kinds: impl IntoIterator<Item = &'a UiNodeKind>) -> bool {
    !(kinds.into_iter())
        .any(|kind| matches!(kind, UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_)))
}

/// What adds the UiNode to an error: its label, and its id, which locates it.
fn at_node(node: &UiNode) -> impl Fn(Error) -> Error + '_ {
    move |error: Error| {
        error
            .context(format!("the node '{}'", node.instance_label))
            .attach(node.id)
    }
}

/// Its system, of `system_nodes` (verified), unwired. A user error on rules
/// in conflict (`DtnParticleSystem::conflicts`), naming their UiNodes.
fn particle_system(
    parts: ParticleSceneParts,
    system_nodes: &ParticleSystemUiNodes,
) -> Result<DtnParticleSystem> {
    let sources = system_nodes.sources();
    let conflicts = DtnParticleSystem::conflicts(parts.dimension, &sources)?;
    if let Some(conflict) = conflicts.first() {
        return Err(conflict_error(parts.ui_graph, conflict));
    }
    let mut system = DtnParticleSystem::new(parts.dimension, sources, MinRateFrom::Input)?;
    system.label = Some(PARTICLES_OUTPUT.to_owned());
    Ok(system)
}

/// The user's error `conflict` is, naming the UiNodes in it, each attached.
/// The editor resolves conflicts as they arise (`resolve_particle_conflicts`),
/// so what reaches here is what it cannot: what two sessions merged.
fn conflict_error(ui_graph: &UiGraph, conflict: &Conflict) -> Error {
    let label = |id: NodeId| {
        (ui_graph.nodes.iter())
            .find(|node| node.id == id)
            .map_or_else(
                || "?".to_owned(),
                |node| format!("'{}'", node.instance_label),
            )
    };
    let (error, nodes) = match conflict {
        Conflict::TwoPopulations(populations) => (
            user_error!(
                "the particle scene has several '{}' nodes",
                TableUse::Population.name()
            )
                .fix("disable all but one: its particles are the rows of one Table"),
            populations.clone(),
        ),
        Conflict::WithPopulation {
            population,
            ui_node,
        } => (
            user_error!(
                "the node {} creates or kills particles, which the rows of the Table into {} keep fixed",
                label(*ui_node),
                label(*population)
            )
            .fix(format!(
                "disable that node, or disable '{}' to let spawners create the particles",
                TableUse::Population.name()
            )),
            vec![*population, *ui_node],
        ),
        Conflict::TwoSets {
            attribute,
            writers,
            ..
        } => {
            let ids: Vec<NodeId> = (writers.iter())
                .map(|writer| match writer {
                    Writer::Column(id) | Writer::Rule(id, _) => *id,
                })
                .collect();
            let names: Vec<String> = ids.iter().map(|id| label(*id)).collect();
            let attribute = match attribute {
                AttributeKey::Role(role) => role.label().to_owned(),
                AttributeKey::Custom(_, id) => id.to_string(),
                AttributeKey::Column(id) => id.to_string(),
                AttributeKey::Source => "source".to_owned(),
            };
            (
                user_error!(
                    "the nodes {} each set the {attribute} of the same particles",
                    names.join(" and ")
                )
                .fix(format!("turn 'Drive {attribute}' off on all but one of them")),
                ids,
            )
        }
    };
    (nodes.into_iter()).fold(error, |error, node| error.attach(node))
}

/// What a particle scene takes and gives: an input per Input UiNode, in
/// [`sort_in_interface_order`], then its minimum rate ([`MIN_RATE_INPUT`]),
/// then the inherited roles its system and the UiNodes its rules, its
/// population, its Table spawners and its renderer read; its particle Table
/// out (and for a pool, its deaths Table and the event of its finishing),
/// then its renderers' images, added. A user
/// error on a scene whose system does not plan (rules in conflict, a pool
/// with no spawner).
pub(crate) fn particle_scene_interface(parts: ParticleSceneParts) -> Result<Interface> {
    let mut inputs: Vec<InputSlot> = Vec::new();
    for node in &parts.ui_graph.nodes {
        if let UiNodeKind::Input(input) = &node.kind {
            inputs.push(
                input
                    .interface_slot(node.input_default.as_ref())
                    .map_err(at_node(node))?,
            );
        }
    }
    sort_in_interface_order(&mut inputs, |input| (input.label(), &input.contract.id));
    let system_nodes = ParticleSystemUiNodes::of(parts).verified()?;
    let system = particle_system(parts, &system_nodes)?;
    inputs.push(min_rate_slot()?);
    let mut outputs = system.readable_outputs();
    let mut roles = inherited_roles(parts.ui_graph, parts.scenes, &system_nodes.all())?;
    // A placed renderer's roles are its UiNode's, among `roles`.
    let renderer_roles: Vec<InheritedRole> = match system_nodes.renderer() {
        // Its renderers' images added into one: the first's alone as it is, several's in
        // the light they add up to, with premultiplied alpha (`DtnAddedImages`).
        Renderer::Placed(renderers) => {
            let mut images = (renderers.iter())
                .map(|renderer| renderer_image(parts, renderer.ui_node))
                .collect::<Result<Vec<_>>>()?;
            let several = images.len() > 1;
            let mut image = (!images.is_empty())
                .then(|| images.swap_remove(0))
                .internal_context("no renderer placed among the placed ones")?;
            if several {
                let OutputContent::Simple(simple) = &mut image.contract.content else {
                    return Err(internal_error!("a renderer's image is no simple output"));
                };
                simple.slot_type = SimpleType::storing(&ADDED_LIGHT_ENCODING, Shape::Image);
                simple.produces = Produces::Fixed(ADDED_LIGHT_ENCODING);
            }
            outputs.push(image);
            Vec::new()
        }
        Renderer::Implicit => {
            let interface = default_particle_renderer().interface()?;
            let (_, image) =
                image_output(&interface).internal_context("a renderer outputs no image")?;
            outputs.push(renamed_image(image)?);
            (interface.inputs.iter())
                .filter_map(|input| input.contract.role.as_ref()?.inherited().cloned())
                .collect()
        }
    };
    let system_roles: Vec<InheritedRole> = (system.input_pins().iter())
        .filter_map(|pin| pin.role()?.inherited().cloned())
        .collect();
    for role in system_roles
        .into_iter()
        .chain(rules_roles(parts, &system_nodes)?)
        .chain(renderer_roles)
    {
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

/// The inherited roles the rules read themselves: the render size, of an
/// image input nothing is wired into, which the lowering plugs with an image
/// of that size.
// TODO(Particles) covered by no test until a rule declares an image input.
fn rules_roles(
    parts: ParticleSceneParts,
    system_nodes: &ParticleSystemUiNodes,
) -> Result<Vec<InheritedRole>> {
    for (index, instance) in &system_nodes.rules {
        let index = *index;
        let node = node_at(parts.ui_graph, index)?;
        let inputs = rule_inputs(&instance.rule, node, parts.dimension)?;
        let unwired_image = inputs.iter().any(|input| {
            let wired = (parts.ui_graph.connections.iter())
                .any(|wire| wire.to == index && wire.to_input.slot == input.contract.id);
            input.contract.slot_type().is_image() && !wired
        });
        if unwired_image {
            return Ok(vec![InheritedRole::render_size()]);
        }
    }
    Ok(Vec::new())
}

/// The inputs of `rule`, which `node` places, in a particle scene of
/// `dimension`: a user error naming the UiNode where it does not compile.
fn rule_inputs<'a>(
    rule: &'a ReflectedRule,
    node: &UiNode,
    dimension: Dimension,
) -> Result<&'a [InputSlot]> {
    let space = match dimension {
        Dimension::Two => "2D",
        Dimension::Three => "3D",
    };
    (rule.inputs(dimension))
        .ok_or_else(|| {
            user_error!("its rule does not compile in a {space} particle scene")
                .fix("delete the node, or edit its rule to compile in it")
        })
        .map_err(at_node(node))
}

/// The Table `wired` is, of what is wired into a population or a Table
/// spawner, which the user knows as `name`. A user error on nothing wired,
/// or no Table.
pub(super) fn particle_table(name: &str, wired: Option<SlotType>) -> Result<Table> {
    let wired = wired.ok_or_else(|| {
        user_error!("nothing is wired into '{name}'")
            .fix("wire a Table into it: its rows are the particles")
    })?;
    wired.as_table().ok_or_else(|| {
        user_error!("what is wired into '{name}' is a {wired}, not a Table")
            .fix("wire a Table into it: its rows are the particles")
    })
}

/// Its minimum rate: the user's, on top of the highest its rules ask for,
/// which its system folds in as a floor (`particle_rules_min_rate`), so a
/// value below it changes nothing. 0 Hz by default: no minimum of the
/// user's, the rules' alone, and with no rule asking, one step a frame.
fn min_rate_slot() -> Result<InputSlot> {
    let mut contract = InputSlotContract::new(
        SlotId::new(MIN_RATE_INPUT)?,
        SimpleType::single(TypeKind::Frequency),
        Accepts::List(vec![Encoding::Frequency(FloatWidth::F64)]),
    );
    if let Some(simple) = contract.simple_mut() {
        simple.domain = Some(Domain::NON_NEGATIVE);
    }
    let editing_spec = EditingSpec::of_soft_range(0.0, 240.0);
    let mut slot =
        InputSlot::new(contract).with_default(Value::Frequency(FrequencyValue(0.0)), editing_spec);
    slot.label = Some("Minimum rate".to_owned());
    slot.description = Some(
        "How often its particles step at least, besides what its rules ask for: each frame steps them as many times as it takes. 0 asks for nothing more than the rules."
            .to_owned(),
    );
    Ok(slot)
}

/// The highest minimum rate the rules of the particle scene `ui_graph`'s
/// system ask for, which it steps at least at, whatever its minimum rate
/// input says; `None` when none asks. A rule left out of it asks for
/// nothing.
pub fn particle_rules_min_rate(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    rules: &ParticleRules,
    dimension: Dimension,
) -> Option<FrequencyValue> {
    let system_nodes = ParticleSystemUiNodes::of(ParticleSceneParts {
        ui_graph,
        scenes,
        rules,
        dimension,
    });
    highest_min_rate((system_nodes.rules.iter()).map(|(_, instance)| instance.rule.as_ref()))
}

/// The image output of the renderer at `index`.
fn renderer_image(parts: ParticleSceneParts, index: UiNodeIndex) -> Result<OutputSlot> {
    let node = node_at(parts.ui_graph, index)?;
    let scene = node
        .kind
        .scene()
        .internal_context("a renderer places no scene")?;
    let interface = parts.scenes.get(scene)?.interface()?;
    let (_, image) = image_output(interface)
        .with_context(|| format!("the renderer '{}' outputs no image", node.instance_label))
        .fix("draw the particles with a renderer outputting an image")
        .map_err(|error| error.attach(node.id))?;
    renamed_image(image)
}

/// A renderer's image output, and its index among its outputs.
fn image_output(interface: &Interface) -> Option<(usize, &OutputSlot)> {
    (interface.outputs.iter().enumerate())
        .find(|(_, output)| output.contract.slot_type().is_image())
}

/// A renderer's image, as the particle scene's output ([`IMAGE_OUTPUT`]).
fn renamed_image(image: &OutputSlot) -> Result<OutputSlot> {
    let mut image = image.clone();
    image.contract.id = SlotId::new(IMAGE_OUTPUT)?;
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
/// and its minimum rate at their defaults: its renderers' images, added.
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
    let ui_graph = parts.ui_graph;
    let system_nodes = ParticleSystemUiNodes::of(parts).verified()?;
    let in_system = system_nodes.all();
    let wanted: Vec<UiNodeIndex> = (ui_graph.connections.iter())
        .filter(|wire| in_system.contains(&wire.to))
        .map(|wire| wire.from)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let super::Lowered {
        mut graph,
        producers,
        mut warnings,
    } = lower(ui_graph, parts.scenes, &wanted, graph, inputs)?;

    let mut system = particle_system(parts, &system_nodes)?;
    // At most one: two are a conflict, which `particle_system` refuses.
    if let Some((index, _)) = system_nodes.populations.first() {
        let node = node_at(ui_graph, *index)?;
        let wires = wires_into(ui_graph, parts.scenes, &mut graph, &producers, *index)
            .map_err(at_node(node))?;
        let producer = (wires.get(&SlotPath::of_slot(graph_ui_node_pin_id())))
            .internal_context("a population of a Table has no wire into it")?;
        system.population()?.connect(producer.producer.clone())?;
    }
    for (index, spawner) in &system_nodes.table_spawners {
        let node = node_at(ui_graph, *index)?;
        let wires = wires_into(ui_graph, parts.scenes, &mut graph, &producers, *index)
            .map_err(at_node(node))?;
        let producer = (wires.get(&SlotPath::of_slot(graph_ui_node_pin_id())))
            .internal_context("a Table spawner of a Table has no wire into it")?;
        system
            .table_spawner(spawner.id)?
            .connect(producer.producer.clone())?;
    }
    system.min_rate_input()?.connect(min_rate);
    for (index, _) in &system_nodes.rules {
        let index = *index;
        let node = node_at(ui_graph, index)?;
        let warned = connect_rule_inputs(parts, &mut graph, &producers, &mut system, index)
            .map_err(at_node(node))?;
        warnings.extend(warned.into_iter().map(at_node(node)));
    }
    plug_unwired_rule_inputs(ui_graph, &mut graph, &mut system)?;
    for (spawner, warning) in system.left_out_columns() {
        let (index, _) = (system_nodes.table_spawners.iter())
            .find(|(_, table_spawner)| table_spawner.id == spawner)
            .internal_context("a Table spawner leaving columns out is no UiNode's")?;
        warnings.push(at_node(node_at(ui_graph, *index)?)(warning));
    }
    let drawn_ids: Vec<SlotId> = (0..system_nodes.filtered_renderers.len())
        .map(|index| Ok(system.drawn_output(index)?.0))
        .collect::<Result<_>>()?;
    let system_outputs = graph.add_node(system);
    let particles = system_outputs.output_pin_named(PARTICLES_OUTPUT)?;
    let drawn: Vec<OutputPin<TypedAtConstruction>> = (drawn_ids.iter())
        .map(|id| system_outputs.output_pin_named(id.as_str()))
        .collect::<Result<_>>()?;
    let mut outputs: Vec<(SlotId, OutputPin<TypedAtConstruction>)> = (system_outputs.iter())
        .map(|(name, producer)| Ok((SlotId::new(name)?, producer.clone())))
        .collect::<Result<_>>()?;
    let image = match system_nodes.renderer() {
        Renderer::Placed(renderers) => {
            let mut images = Vec::new();
            for renderer in renderers {
                let drawn_particles = match renderer.drawn_table {
                    Some(index) => (drawn.get(index))
                        .internal_context("a filtered renderer without its drawn Table")?
                        .clone(),
                    None => particles.clone(),
                };
                let node = node_at(ui_graph, renderer.ui_node)?;
                let (image, warned) = place_renderer(
                    parts,
                    &mut graph,
                    &producers,
                    renderer.ui_node,
                    drawn_particles,
                )
                .map_err(at_node(node))?;
                warnings.extend(warned.into_iter().map(at_node(node)));
                images.push(image);
            }
            added_images(&mut graph, images)?
        }
        Renderer::Implicit => place_implicit_renderer(&mut graph, particles)?,
    };
    outputs.push((SlotId::new(IMAGE_OUTPUT)?, image));
    Ok(LoweredParticles {
        graph,
        outputs,
        warnings,
    })
}

/// Plugs each input of `system`'s rules nothing is wired into: an image with
/// black at the render size, a value with the entry of the value store its
/// UiNode's input is keyed by, as any UiNode's.
fn plug_unwired_rule_inputs(
    ui_graph: &UiGraph,
    graph: &mut DataGraph,
    system: &mut DtnParticleSystem,
) -> Result<()> {
    let owners: HashMap<String, (NodeId, SlotId)> = (system.input_pins().iter())
        .filter_map(|pin| {
            let (rule, slot) = system.rule_of_input(pin.name())?;
            Some((pin.name().to_owned(), (rule, slot.clone())))
        })
        .collect();
    plug_unwired_image_inputs_with(graph, system, |graph, _| {
        let size = graph.render_size();
        flat_color_image(graph, size, ColorValue::BLACK)
    })?;
    plug_unwired_value_inputs_with_stored_reads(graph, system, |pin| {
        let (node, slot) = owners.get(pin).with_internal_context(|| {
            format!("the particle system's input '{pin}' is no rule's")
        })?;
        Ok(ValueKey::UnwiredNodeInput {
            scene: ui_graph.scene,
            node: *node,
            slot: SlotPath::of_slot(slot.clone()),
        })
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
        let input = (rule_inputs(rule, node, parts.dimension)?.iter())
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
    let particles_id = renderer_table_input(interface)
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
    debug_assert!(
        !wired.keys().any(|path| path.slot == particles_id),
        "a renderer is drawn the particles only while unwired (`draws_particles`)"
    );
    let placement = interface.placement(|input| match *input == particles_id {
        true => Some(particles_type.clone()),
        false => produced_slot_type(&wired.get(&SlotPath::of_slot(input.clone()))?.producer),
    })?;
    let bound = bound_slots_of(parts.scenes, call, interface, &placement)?;
    let update_rate =
        (ui_node.update_rate).map(|rate| graph.add_node(DtnConstant::new(rate.clone())));
    let (mut node, warnings) = scene.place(&ui_node.instance_label, &bound, update_rate)?;
    node.call_site = Some(ui_node.id);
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
    let placement = interface.placement(|input| match input == particles_id {
        true => particles_type.clone(),
        false => None,
    })?;
    // Its render size, playing an inherited role, it asks its graph for.
    let mut node = renderer.data_node(&BoundSlots::of_types(placement.bound_types))?;
    node.input_pin(particles_id.as_str())?.connect(particles)?;
    // Nothing edits them: each other input is its default, a constant.
    plug_unwired_value_inputs_with_constants(graph, &mut *node)?;
    let (index, _) = image_output(&interface).internal_context("a renderer outputs no image")?;
    graph.add_erased_node(node).at(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::built_in_scenes;
    use crate::ui_graph::UiConnection;
    use crate::{BuiltInScene, ParticleRuleText, RuleCall, RuleId, SceneCall};
    use glsl_utils::NAGA_STACK_SIZE;
    use scene_format::{CallableScene, FileOnDisk, SceneHashes, SceneId};
    use slots::Role;
    use std::sync::Arc;
    use table::{ColumnDeclaration, RowsLocation, TableSource};
    use tasks::{Config, Tasks};

    const SCENE: SceneId = SceneId::from_raw(10);
    const SPRAY: RuleId = RuleId::from_raw(11);
    const SPRITES: SceneId = SceneId::from_raw(12);
    const WORDS: SceneId = SceneId::from_raw(13);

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
        let words = TableSource {
            columns: vec![
                ColumnDeclaration {
                    id: SlotId::new("text").unwrap(),
                    kind: TypeKind::Text,
                    alpha: None,
                    role: None,
                    label: None,
                },
                ColumnDeclaration {
                    id: SlotId::new("at").unwrap(),
                    kind: TypeKind::Vector2,
                    alpha: None,
                    role: Some(Role::Element(ElementRole::Position)),
                    label: None,
                },
                ColumnDeclaration {
                    id: SlotId::new("weight").unwrap(),
                    kind: TypeKind::Number,
                    alpha: None,
                    role: None,
                    label: None,
                },
            ],
            rows: RowsLocation::Csv(FileOnDisk {
                path: "words.csv".into(),
                content_hash: None,
            }),
        };
        let hashes = SceneHashes::of_whole_source(1);
        scenes.insert_keeping_compiles(CallableScene::from_source(WORDS, "words", hashes, words));
        scenes
    }

    fn graph(nodes: Vec<UiNodeKind>) -> UiGraph {
        UiGraph::of_kinds(SCENE, nodes)
    }

    fn interface(ui_graph: &UiGraph) -> Result<Interface> {
        particle_scene_interface(ParticleSceneParts {
            ui_graph,
            scenes: &scenes(),
            rules: &rules(),
            dimension: Dimension::Two,
        })
    }

    /// A pool gives its Table, its deaths Table, the event of its finishing and its image, and
    /// takes its minimum rate, by default asking for nothing more than its rules, whose
    /// rate is folded in apart.
    #[test]
    fn a_pool_takes_its_minimum_rate_on_top_of_its_rules() {
        let ui_graph = graph(vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })]);
        let interface = interface(&ui_graph).unwrap();
        let min_rate = interface.input(MIN_RATE_INPUT).unwrap();
        assert_eq!(
            min_rate.default,
            Some(Value::Frequency(FrequencyValue(0.0)))
        );
        assert_eq!(
            particle_rules_min_rate(&ui_graph, &scenes(), &rules(), Dimension::Two),
            Some(FrequencyValue(60.0))
        );
        let outputs: Vec<&str> = (interface.outputs.iter())
            .map(|output| output.contract.id.as_str())
            .collect();
        assert_eq!(outputs, ["particles", "deaths", "finished", "image"]);
    }

    /// With no renderer placed, the sprite renderer draws the particles at
    /// all its defaults: the scene gives an image, which its preview shows.
    #[test]
    fn a_scene_with_no_renderer_draws_its_particles_as_sprites() {
        let ui_graph = graph(vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })]);
        let interface = interface(&ui_graph).unwrap();
        let image =
            (interface.outputs.iter()).find(|output| output.contract.id.as_str() == "image");
        assert!(image.unwrap().contract.slot_type().is_image());
        let (graph, warnings) =
            build_particle_preview_graph(&ui_graph, &scenes(), &rules(), Dimension::Two).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let (_, shown) = &graph.outputs()[0];
        assert!(shown.data_type().as_slot().is_some_and(SlotType::is_image));
        compile(graph);
    }

    fn compile(graph: DataGraph) -> runtime::operations::Module {
        let tasks = Tasks::new(Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..Config::default()
        })
        .unwrap();
        let compiled = tasks.run_and_wait("compile", |task| async move {
            compiler::compile_root(Box::new(graph), &task).await
        });
        tasks.shutdown();
        compiled.unwrap().0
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
        let module = compile(graph);
        let read_from_the_rule = (module.stored_reads().unwrap().iter()).any(|read| {
            matches!(&read.key, ValueKey::UnwiredNodeInput { node, slot, .. }
                if *node == NodeId::new(0, 1) && slot.to_string() == "speed")
        });
        assert!(read_from_the_rule);
    }

    /// A Sprites fed a Table by a wire draws that Table, not the scene's
    /// particles: it is no renderer, and the implicit one draws the scene.
    /// Unwired, it is the renderer.
    #[test]
    fn only_an_unwired_renderer_draws_the_particles() {
        let mut ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(WORDS)),
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(SPRITES)),
        ]);
        let (scenes, rules) = (scenes(), rules());
        let renderers = |ui_graph: &UiGraph| {
            ParticleSystemUiNodes::of(ParticleSceneParts {
                ui_graph,
                scenes: &scenes,
                rules: &rules,
                dimension: Dimension::Two,
            })
            .renderers
        };
        assert_eq!(renderers(&ui_graph), [UiNodeIndex(2)]);
        ui_graph.connections.push(UiConnection {
            from: UiNodeIndex(0),
            from_output: SlotPath::of_slot(SlotId::new("table").unwrap()),
            to: UiNodeIndex(2),
            to_input: SlotPath::of_slot(SlotId::new("particles").unwrap()),
            conversion: None,
        });
        assert!(renderers(&ui_graph).is_empty());
        let (graph, warnings) =
            build_particle_preview_graph(&ui_graph, &scenes, &rules, Dimension::Two).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        compile(graph);
    }

    /// Two renderers each drawing the particles passing its filter draw into
    /// the scene's one image, which its preview shows; a condition that does
    /// not compile is the user's error, on its renderer.
    #[test]
    fn two_filtered_renderers_draw_into_one_image() {
        let mut ui_graph = graph(vec![
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(SPRITES)),
            UiNodeKind::Scene(SceneCall::new(SPRITES)),
        ]);
        for (index, condition) in [(1, "position.x < 0.0"), (2, "position.x >= 0.0")] {
            ui_graph.nodes[index].filter.condition = Some(condition.to_owned());
        }
        let both = interface(&ui_graph).unwrap();
        let images = (both.outputs.iter())
            .filter(|output| output.contract.slot_type().is_image())
            .count();
        assert_eq!(images, 1);
        let (graph, warnings) =
            build_particle_preview_graph(&ui_graph, &scenes(), &rules(), Dimension::Two).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        compile(graph);

        ui_graph.nodes[2].filter.condition = Some("position.x >=".to_owned());
        let error = interface(&ui_graph).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert_eq!(
            error.find_all::<NodeId>().last().copied(),
            Some(&NodeId::new(0, 3))
        );
    }

    /// `nodes` after a Table of words, wired into each population and Table
    /// spawner among them.
    fn graph_of_words(nodes: Vec<UiNodeKind>) -> UiGraph {
        let mut kinds = vec![UiNodeKind::Scene(SceneCall::new(WORDS))];
        kinds.extend(nodes);
        let mut ui_graph = graph(kinds);
        ui_graph.connections = (ui_graph.nodes.iter().enumerate())
            .filter(|(_, node)| matches!(node.kind, UiNodeKind::TableOfParticles(_)))
            .map(|(index, _)| UiConnection {
                from: UiNodeIndex(0),
                from_output: SlotPath::of_slot(SlotId::new("table").unwrap()),
                to: UiNodeIndex(index),
                to_input: SlotPath::of_slot(graph_ui_node_pin_id()),
                conversion: None,
            })
            .collect();
        ui_graph
    }

    fn population() -> UiNodeKind {
        TableUse::Population.kind()
    }

    /// Its particles are the rows of one Table: the user's error, pointing
    /// at the populations.
    #[test]
    fn two_populations_are_refused() {
        let error = interface(&graph_of_words(vec![population(), population()])).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert!(error.find::<NodeId>().is_some());
    }

    /// A population keeps its particles: a spawner beside it is the user's
    /// error, pointing at the spawner, never ours.
    #[test]
    fn a_spawner_beside_a_population_is_refused() {
        let ui_graph = graph_of_words(vec![
            population(),
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
        ]);
        let error = interface(&ui_graph).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        // The outermost UiNode attached, which the editor locates the error at.
        let located = error.find_all::<NodeId>().last().copied();
        assert_eq!(located, Some(&NodeId::new(0, 3)));
    }

    /// A disabled population is left out, kept with its wiring: its spawner
    /// makes a pool, which gives the event of its finishing.
    #[test]
    fn a_disabled_population_is_left_out() {
        let mut ui_graph = graph_of_words(vec![
            population(),
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
        ]);
        ui_graph.nodes[1].enabled = false;
        let interface = interface(&ui_graph).unwrap();
        assert!((interface.outputs.iter()).any(|output| output.contract.id.as_str() == "finished"));
    }

    /// A Table spawner of the words makes a pool of the Table wired into it,
    /// no spawner rule needed: the scene gives its deaths Table and the event
    /// of its finishing, and its preview compiles, warning on the Table
    /// spawner that the words are left out of the particle Table.
    #[test]
    fn a_table_spawner_makes_a_pool_of_the_table_wired_into_it() {
        let ui_graph = graph_of_words(vec![table_spawner()]);
        let interface = interface(&ui_graph).unwrap();
        for output in ["deaths", "finished"] {
            assert!(
                (interface.outputs.iter()).any(|slot| slot.contract.id.as_str() == output),
                "{output}"
            );
        }
        let (graph, warnings) =
            build_particle_preview_graph(&ui_graph, &scenes(), &rules(), Dimension::Two).unwrap();
        let [warning] = &warnings[..] else {
            panic!("{warnings:?}");
        };
        assert_eq!(warning.find::<NodeId>(), Some(&ui_graph.nodes[1].id));
        compile(graph);
    }

    /// A filter's condition reads the columns a Table spawner's particles
    /// copy from their rows by their name - a rule's and a renderer's - and
    /// the preview compiles; a name no role nor column has is the user's
    /// error, on the UiNode filtered by it.
    #[test]
    fn a_filter_reads_a_table_spawner_s_columns() {
        let mut ui_graph = graph_of_words(vec![
            table_spawner(),
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(SPRITES)),
        ]);
        for index in [2, 3] {
            ui_graph.nodes[index].filter.condition = Some("weight > 1.0".to_owned());
        }
        let (graph, _) =
            build_particle_preview_graph(&ui_graph, &scenes(), &rules(), Dimension::Two).unwrap();
        compile(graph);

        ui_graph.nodes[2].filter.condition = Some("heaviness > 1.0".to_owned());
        let error = interface(&ui_graph).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert_eq!(
            error.find_all::<NodeId>().last().copied(),
            Some(&ui_graph.nodes[2].id)
        );
    }

    /// A Table spawner creates particles, which a population's rows keep
    /// fixed: beside one, the user's error, pointing at both.
    #[test]
    fn a_table_spawner_beside_a_population_is_refused() {
        let error = interface(&graph_of_words(vec![population(), table_spawner()])).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert!(error.find::<NodeId>().is_some());
    }

    fn table_spawner() -> UiNodeKind {
        TableUse::Spawner.kind()
    }

    /// An Init rule setting where particles start writes over the Table's
    /// column of their position: no conflict, and said, never silent.
    #[test]
    fn an_init_rule_overrides_the_population_s_column_and_says_so() {
        const SPHERE: RuleId = RuleId::from_raw(14);
        let sphere = ParticleRuleText {
            text: "```json5\n{}\n```\n```wgsl\nstruct InitOut { position: Vec }\nfn init() -> InitOut { return InitOut(Vec()); }\n```\n".to_owned(),
        };
        let mut rules = rules();
        rules.insert(SPHERE, Ok(Arc::new(sphere.reflect().unwrap())));
        let ui_graph = graph_of_words(vec![
            population(),
            UiNodeKind::Rule(RuleCall { entry: SPHERE }),
        ]);
        let parts = ParticleSceneParts {
            ui_graph: &ui_graph,
            scenes: &scenes(),
            rules: &rules,
            dimension: Dimension::Two,
        };
        particle_scene_interface(parts).unwrap();
        let overridden =
            crate::ui_graph::overridden_columns(&ui_graph, &scenes(), &rules, Dimension::Two);
        assert_eq!(
            overridden,
            [crate::ui_graph::ColumnOverride {
                ui_node: NodeId::new(0, 2),
                column: SlotId::new("at").unwrap(),
                rule: NodeId::new(0, 3),
            }]
        );
    }
}
