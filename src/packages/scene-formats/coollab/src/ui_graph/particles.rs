//! A particle scene's UiGraph lowered (`ParticleScene`): its Rule UiNodes,
//! its population and its Table spawners into one `DtnParticleSystem`, with
//! those of each particle scene placed in it, a pack, inlined (`Pack`),
//! every UiNode they read through the graph lowering, and its renderers - a
//! pack's too - fed the system's particle Table - or a filtered renderer, its
//! Table of the particles passing its filter - their renderer input left
//! unwired and filled implicitly, their images added; or with no renderer
//! placed, the sprite renderer at its defaults, which no UiNode places.

use super::place::bound_slots_of;
use super::wiring::{
    NodeWires, Target, ancestors, connect_and_plug, converted_producer, unwired_image, wires_into,
};
use super::{InputsFrom, UiGraph, UiNode, UiNodeIndex, lower, node_at, upstream_of};
use crate::built_in::default_particle_renderer;
use crate::graph_scene::{inherited_roles, wired_type};
use crate::particle_scene::{ParticleRules, ParticleScene};
use crate::ui_node_kind::graph_ui_node_pin_id;
use crate::{RuleId, TableUse, UiNodeKind, sort_in_interface_order};
use compiler::BoundSlots;
use compiler::data_graph::{DataGraph, DataNode};
use compiler::image::{ADDED_LIGHT_ENCODING, DtnAddedImages};
use compiler::ir::{DtnConstant, DtnStoredReadDyn};
use compiler::particles::{
    AttributeKey, Conflict, Dimension, DtnParticleSystem, MinRateFrom, ParticleFilter,
    ParticlePopulation, ParticleRuleInstance, ParticleSources, ParticleTableSpawner, ReflectedRule,
    StageKind, Writer, drive_toggle, drive_toggle_id, highest_min_rate,
};
use compiler::pin::{
    IntoOutputPin, OutputPin, OutputPins, TypedAtConstruction, produced_slot_type,
};
use compiler::{
    plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_constants,
    plug_unwired_value_inputs_with_stored_reads,
};
use runtime::EntryDeclaration;
use runtime::operations::prelude::{DataType, DtyColorImage, DtyFrequency};
use runtime::{NodeId, ValueKey};
use scene_format::{CallableScenes, SceneId};
use slots::prelude::{BoolValue, FrequencyValue, Value};
use slots::{
    Accepts, Archetype, ArchetypePart, BoolWidth, Domain, EditingSpec, ElementRole, Encoding,
    FloatWidth, InheritedRole, InputSlot, InputSlotContract, Interface, OutputContent, OutputSlot,
    Produces, Shape, SimpleType, SlotId, SlotPath, SlotType, Table, TypeKind,
    refused_wire_into_value_only,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use strum::IntoEnumIterator;
use utils::{
    Error, OptionExt, Result, ResultExt, internal_error, stable_hash_two_strings, user_error,
};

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
/// each with its Table, its renderers, and its packs, each inlining the
/// particle scene it places - and what keeps a UiNode out of it, naming that
/// UiNode. Its lowering refuses on the first error; its conflicts'
/// resolution and its hints read what is left.
///
/// The ids of what makes and steps particles are the ids its system knows them
/// by: a UiNode's own in the scene compiled, and inside a pack, namespaced by
/// the pack's UiNode ([`namespaced`]), so two placements of one scene are two
/// independent sets, whose states survive recompiles and relabels.
pub(super) struct ParticleSystemUiNodes<'a> {
    /// The scene they are UiNodes of: the one compiled, or the one a pack
    /// places.
    pub parts: ParticleSceneParts<'a>,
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
    /// The particle scenes placed in it, each inlined into its system.
    pub packs: Vec<Pack<'a>>,
    /// A rule that does not load or compile in the scene's dimension, a
    /// population or a Table spawner of no Table, a filter's condition that
    /// does not compile, a pack that cannot be inlined.
    pub errors: Vec<Error>,
}

/// A particle scene placed in another, its *host*: a `UiNodeKind::Scene` call
/// inlined rather than called, behaving like one rule. Its rules, populations,
/// Table spawners and - while its "include renderers" toggle is on - its
/// renderers join its host's system, its own implicit renderer never; each of
/// its toggles turned off turns off that role on every rule of it, and its
/// filter applies to all of them on top of their own. The host's mode,
/// capacity, dimension and minimum rate apply. See `279-Particle Scene.md`.
pub(super) struct Pack<'a> {
    /// The UiNode placing it, in its host.
    pub ui_node: UiNodeIndex,
    /// Its scene's, its ids namespaced by the pack's UiNode.
    pub system: ParticleSystemUiNodes<'a>,
}

/// The id of a pack's compile-time toggle bringing its renderers into its host.
pub const INCLUDE_RENDERERS: &str = "include_renderers";

impl<'a> ParticleSystemUiNodes<'a> {
    pub fn of(parts: ParticleSceneParts<'a>) -> Self {
        Self::inlined_in(parts, &[])
    }

    /// Those of `parts`, inlined as a pack into the scenes `hosts`, the
    /// outermost first: none for the scene compiled.
    fn inlined_in(parts: ParticleSceneParts<'a>, hosts: &[SceneId]) -> Self {
        let mut system = ParticleSystemUiNodes {
            parts,
            rules: Vec::new(),
            populations: Vec::new(),
            table_spawners: Vec::new(),
            renderers: Vec::new(),
            filtered_renderers: Vec::new(),
            packs: Vec::new(),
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
                    if let Some(scene) = packed_scene(parts.scenes, call.scene) {
                        if node.enabled {
                            match pack(parts, hosts, index, scene) {
                                Ok(pack) => system.packs.push(pack),
                                Err(error) => system.errors.push(error),
                            }
                        }
                    } else if draws_particles(parts.ui_graph, parts.scenes, index, call.scene) {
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
        system.resolve_pack_sources();
        system.leave_out_uncompilable_filters();
        system
    }

    /// Reads each source a filter names that is a pack as the sources inside it, and applies each
    /// pack's filter to its rules: a pack counts as one source, all its own.
    fn resolve_pack_sources(&mut self) {
        let packed: Vec<(NodeId, Vec<NodeId>)> = (self.packs.iter())
            .filter_map(|pack| {
                let node = self.parts.ui_graph.nodes.get(pack.ui_node.0)?;
                Some((node.id, pack.system.source_ids()))
            })
            .collect();
        let resolve = |filter: &ParticleFilter| ParticleFilter {
            sources: (filter.sources.iter())
                .flat_map(|source| {
                    match packed.iter().find(|(pack, _)| pack == source) {
                        // A pack of no source keeps its own id, which no particle's source is.
                        Some((_, inside)) if !inside.is_empty() => inside.clone(),
                        Some(_) | None => vec![*source],
                    }
                })
                .collect(),
            condition: filter.condition.clone(),
        };
        for (_, instance) in &mut self.rules {
            instance.filter = resolve(&instance.filter);
        }
        for (_, filter) in &mut self.filtered_renderers {
            *filter = resolve(filter);
        }
        let ui_graph = self.parts.ui_graph;
        for pack in &mut self.packs {
            if let Some(node) = ui_graph.nodes.get(pack.ui_node.0)
                && !node.filter.lets_every_particle_pass()
            {
                pack.system.filter_rules(&resolve(&node.filter));
            }
        }
    }

    /// Leaves out each rule and renderer whose filter's condition does not compile over the
    /// roles and the columns its Table spawners copy into their particles, its error kept, and
    /// each pack whose own filter's condition does not.
    fn leave_out_uncompilable_filters(&mut self) {
        let parts = self.parts;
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
        self.packs.retain(|pack| {
            (parts.ui_graph.nodes.get(pack.ui_node.0))
                .is_none_or(|node| verify(pack.ui_node, &node.filter))
        });
        self.errors.extend(errors);
    }

    /// Itself, unless something kept a UiNode out: the first such error.
    fn verified(mut self) -> Result<Self> {
        match self.errors.is_empty() {
            true => Ok(self),
            false => Err(self.errors.remove(0)),
        }
    }

    /// The renderers drawing its particles, each with the scene it is a UiNode of: its own, then
    /// those its packs bring, in the order their filters are in its sources'
    /// `renderer_filters`. None draws with the sprite renderer at its defaults
    /// ([`place_implicit_renderer`]).
    // TODO(Particles) alpha blending composed in any order, once step 11's forward pass brings
    // order-independent transparency: the images' light is added, which only additive renderers
    // draw, and their alphas combine as coverage (`DtnAddedImages`).
    fn placed_renderers(&self) -> Vec<(ParticleSceneParts<'a>, UiNodeIndex)> {
        (self.renderers.iter())
            .map(|index| (self.parts, *index))
            .chain((self.packs.iter()).flat_map(|pack| pack.system.placed_renderers()))
            .collect()
    }

    /// What makes its system's particles, and steps them: its own, then its packs'.
    pub fn sources(&self) -> ParticleSources {
        let mut sources = ParticleSources::default();
        self.add_sources_to(&mut sources);
        sources
    }

    fn add_sources_to(&self, sources: &mut ParticleSources) {
        (sources.rules).extend(self.rules.iter().map(|(_, instance)| instance.clone()));
        (sources.populations).extend(
            self.populations
                .iter()
                .map(|(_, population)| population.clone()),
        );
        (sources.table_spawners).extend(
            self.table_spawners
                .iter()
                .map(|(_, spawner)| spawner.clone()),
        );
        (sources.renderer_filters).extend(
            self.filtered_renderers
                .iter()
                .map(|(_, filter)| filter.clone()),
        );
        for pack in &self.packs {
            pack.system.add_sources_to(sources);
        }
    }

    /// The rules of its system, its packs' included.
    pub fn all_rules(&self) -> Vec<&ParticleRuleInstance> {
        (self.rules.iter().map(|(_, instance)| instance))
            .chain(self.packs.iter().flat_map(|pack| pack.system.all_rules()))
            .collect()
    }

    /// The UiNodes of its scene its system reads: those forming it, and its packs.
    fn all(&self) -> Vec<UiNodeIndex> {
        (self.rules.iter().map(|(index, _)| *index))
            .chain(self.populations.iter().map(|(index, _)| *index))
            .chain(self.table_spawners.iter().map(|(index, _)| *index))
            .chain(self.renderers.iter().copied())
            .chain(self.packs.iter().map(|pack| pack.ui_node))
            .collect()
    }

    /// The ids of what spawns its particles - its populations, its Table spawners and its spawner
    /// rules - its packs' included: what a filter naming it as a source names.
    fn source_ids(&self) -> Vec<NodeId> {
        (self.populations.iter().map(|(_, population)| population.id))
            .chain(self.table_spawners.iter().map(|(_, spawner)| spawner.id))
            .chain(
                (self.rules.iter())
                    .filter(|(_, instance)| instance.rule.stage(StageKind::EmitCount).is_some())
                    .map(|(_, instance)| instance.id),
            )
            .chain(self.packs.iter().flat_map(|pack| pack.system.source_ids()))
            .collect()
    }

    /// Whether its system knows a rule, a population or a Table spawner by `id`, its packs'
    /// included.
    fn holds(&self, id: NodeId) -> bool {
        (self.rules.iter()).any(|(_, instance)| instance.id == id)
            || (self.populations.iter()).any(|(_, population)| population.id == id)
            || (self.table_spawners.iter()).any(|(_, spawner)| spawner.id == id)
            || (self.packs.iter()).any(|pack| pack.system.holds(id))
    }

    /// The UiNode of its scene the rule, population or Table spawner its system knows by `id` is:
    /// itself, or the pack holding it; `None` for an id it does not know.
    pub fn owner_of(&self, id: NodeId) -> Option<NodeId> {
        let own = (self.rules.iter()).any(|(_, instance)| instance.id == id)
            || (self.populations.iter()).any(|(_, population)| population.id == id)
            || (self.table_spawners.iter()).any(|(_, spawner)| spawner.id == id);
        if own {
            return Some(id);
        }
        let pack = self.packs.iter().find(|pack| pack.system.holds(id))?;
        Some(self.parts.ui_graph.nodes.get(pack.ui_node.0)?.id)
    }

    /// `conflict`, each id its system knows read as the UiNode of its scene it is
    /// ([`Self::owner_of`]): a pack as one rule. `None` for a conflict within one pack, its own
    /// scene's to resolve.
    pub fn between_ui_nodes(&self, conflict: &Conflict) -> Option<Conflict> {
        let owner = |id: NodeId| self.owner_of(id).unwrap_or(id);
        match conflict {
            Conflict::TwoPopulations(populations) => {
                let mut owners: Vec<NodeId> = Vec::new();
                for population in populations {
                    let owner = owner(*population);
                    if !owners.contains(&owner) {
                        owners.push(owner);
                    }
                }
                (owners.len() > 1).then_some(Conflict::TwoPopulations(owners))
            }
            Conflict::WithPopulation {
                population,
                ui_node,
            } => {
                let (population, ui_node) = (owner(*population), owner(*ui_node));
                (population != ui_node).then_some(Conflict::WithPopulation {
                    population,
                    ui_node,
                })
            }
            Conflict::TwoSets {
                attribute,
                at,
                writers,
            } => {
                let writers: Vec<Writer> = (writers.iter())
                    .map(|writer| match writer {
                        Writer::Column(id) => Writer::Column(owner(*id)),
                        Writer::Rule(id, kind) => Writer::Rule(owner(*id), *kind),
                    })
                    .collect();
                let id_of = |writer: &Writer| match writer {
                    Writer::Column(id) | Writer::Rule(id, _) => *id,
                };
                let first = writers.first().map(id_of);
                let within_one = (writers.iter()).all(|writer| Some(id_of(writer)) == first);
                (!within_one).then(|| Conflict::TwoSets {
                    attribute: attribute.clone(),
                    at: *at,
                    writers,
                })
            }
        }
    }

    /// Where the value of each run-time input of its system's rules is kept while nothing is
    /// wired into it, by the id its system knows the rule by: the scene and the UiNode placing
    /// it, as any UiNode's input.
    fn rule_origins(&self) -> HashMap<NodeId, (SceneId, NodeId)> {
        let ui_graph = self.parts.ui_graph;
        let mut origins: HashMap<NodeId, (SceneId, NodeId)> = (self.rules.iter())
            .filter_map(|(index, instance)| {
                let node = ui_graph.nodes.get(index.0)?;
                Some((instance.id, (ui_graph.scene, node.id)))
            })
            .collect();
        for pack in &self.packs {
            origins.extend(pack.system.rule_origins());
        }
        origins
    }

    /// Its ids, its packs' included, as the system of a host knows them, inlining it by
    /// the pack UiNode `pack`.
    fn namespace(&mut self, pack: NodeId) {
        let within = |id: &mut NodeId| *id = namespaced(*id, pack);
        let filter_within =
            |filter: &mut ParticleFilter| filter.sources.iter_mut().for_each(within);
        for (_, instance) in &mut self.rules {
            within(&mut instance.id);
            filter_within(&mut instance.filter);
        }
        for (_, population) in &mut self.populations {
            within(&mut population.id);
        }
        for (_, spawner) in &mut self.table_spawners {
            within(&mut spawner.id);
        }
        for (_, filter) in &mut self.filtered_renderers {
            filter_within(filter);
        }
        for inner in &mut self.packs {
            inner.system.namespace(pack);
        }
    }

    /// Turns off `roles` on all its rules, its packs' included.
    fn turn_off(&mut self, roles: &HashSet<ElementRole>) {
        for (_, instance) in &mut self.rules {
            instance.undriven.extend(roles.iter().copied());
        }
        for pack in &mut self.packs {
            pack.system.turn_off(roles);
        }
    }

    /// Applies `filter` to all its rules, its packs' included, on top of their own - but its
    /// spawners, which have no particle to test yet (`takes_a_filter`): a rule left passing no
    /// particle is left out.
    fn filter_rules(&mut self, filter: &ParticleFilter) {
        self.rules.retain_mut(|(_, instance)| {
            if instance.rule.stage(StageKind::EmitCount).is_some() {
                return true;
            }
            match filter.and(&instance.filter) {
                Some(both) => {
                    instance.filter = both;
                    true
                }
                None => false,
            }
        });
        for pack in &mut self.packs {
            pack.system.filter_rules(filter);
        }
    }

    /// Leaves out its renderers, its packs' included.
    fn drop_renderers(&mut self) {
        self.renderers.clear();
        self.filtered_renderers.clear();
        for pack in &mut self.packs {
            pack.system.drop_renderers();
        }
    }
}

/// The id a host's system knows the UiNode `id` of a scene by, inlined by the pack UiNode `pack`:
/// stable across runs, recompiles and relabels, and another for each placement.
pub(super) fn namespaced(id: NodeId, pack: NodeId) -> NodeId {
    NodeId::new(
        stable_hash_two_strings(&pack.to_string(), &id.to_string()),
        0,
    )
}

/// The particle scene the scene `scene` of `scenes` is: one placed in a particle scene is a pack.
/// `None` for a scene of another format, or one that does not load.
pub fn packed_scene(scenes: &CallableScenes, scene: SceneId) -> Option<&ParticleScene> {
    scenes.get(scene).ok()?.source::<ParticleScene>()
}

/// The pack the UiNode at `index` of the scene `parts` places, inlining `scene` (its error, naming
/// the UiNode, its scene's errors included): refused when `scene` is of another dimension, or
/// among `hosts` or `parts` - a scene placing itself, directly or through other packs.
fn pack<'a>(
    parts: ParticleSceneParts<'a>,
    hosts: &[SceneId],
    index: UiNodeIndex,
    scene: &'a ParticleScene,
) -> Result<Pack<'a>> {
    let node = node_at(parts.ui_graph, index)?;
    let inner = scene.parts();
    if inner.dimension != parts.dimension {
        return Err(user_error!(
            "it places a {} particle scene in a {} one",
            inner.dimension.label(),
            parts.dimension.label()
        )
        .fix(format!(
            "delete it: only a {} particle scene joins this one",
            parts.dimension.label()
        )))
        .map_err(at_node(node));
    }
    let mut placing: Vec<SceneId> = hosts.to_vec();
    placing.push(parts.ui_graph.scene);
    if placing.contains(&inner.ui_graph.scene) {
        return Err(
            user_error!("it places a particle scene that places the scene holding it")
                .fix("delete it: no scene runs inside itself"),
        )
        .map_err(at_node(node));
    }
    let mut system = ParticleSystemUiNodes::inlined_in(inner, &placing);
    if let Some(error) = system.errors.first() {
        return Err(at_node(node)(error.clone()));
    }
    system.namespace(node.id);
    let undriven: HashSet<ElementRole> = ElementRole::iter()
        .filter(|role| is_off(node, &drive_toggle_id(*role)))
        .collect();
    system.turn_off(&undriven);
    if is_off(node, &include_renderers_id()) {
        system.drop_renderers();
    }
    Ok(Pack {
        ui_node: index,
        system,
    })
}

/// The id of a pack's toggle [`INCLUDE_RENDERERS`].
fn include_renderers_id() -> SlotId {
    SlotId::normalized_from(INCLUDE_RENDERERS)
}

/// Whether the compile-time toggle `id` of `node`, on by default, is set off.
fn is_off(node: &UiNode, id: &SlotId) -> bool {
    matches!(
        node.compile_time_values.get(id),
        Some(Value::Bool(BoolValue(false)))
    )
}

/// The pins of a pack placing the particle scene `parts`: those of a rule - the scene's inputs,
/// one `drive_<role>` toggle per role its enabled rules drive, its packs' included (off turns
/// that role off on every one of them), and [`INCLUDE_RENDERERS`]. No output: its particles are
/// its host's. Its minimum rate is not one: the host's applies.
pub(crate) fn pack_pins(parts: ParticleSceneParts) -> Result<Interface> {
    let mut inputs = input_slots(parts.ui_graph)?;
    let system = ParticleSystemUiNodes::of(parts);
    let rules = system.all_rules();
    let drives = |role: ElementRole| {
        let toggle = drive_toggle_id(role);
        (rules.iter()).any(|instance| {
            !instance.undriven.contains(&role)
                && (instance.rule.inputs(parts.dimension))
                    .is_some_and(|inputs| inputs.iter().any(|input| input.contract.id == toggle))
        })
    };
    inputs.extend(
        ElementRole::iter()
            .filter(|role| drives(*role))
            .map(drive_toggle),
    );
    inputs.push(include_renderers_toggle());
    let interface = Interface {
        inputs,
        outputs: Vec::new(),
        functions: Vec::new(),
    };
    interface
        .verify()
        .fix("rename the scene's Input named like one of its toggles")?;
    Ok(interface)
}

/// A pack's toggle bringing its renderers into its host: a compile-time Bool, on by default.
fn include_renderers_toggle() -> InputSlot {
    let mut contract = InputSlotContract::new(
        include_renderers_id(),
        SimpleType::single(TypeKind::Bool),
        Accepts::only(Encoding::Bool(BoolWidth::Native)),
    );
    contract.compile_time = true;
    let mut toggle =
        InputSlot::new(contract).with_default(Value::Bool(BoolValue(true)), EditingSpec::default());
    toggle.label = Some("Include renderers".to_owned());
    toggle.description = Some(
        "Whether the renderers of the particle scene it places draw here too. Its own default renderer never does: with no renderer placed here nor brought by a pack, this scene draws with its own."
            .to_owned(),
    );
    toggle
}

/// The inputs of the particle scene `ui_graph`, one per Input UiNode, in
/// [`sort_in_interface_order`].
fn input_slots(ui_graph: &UiGraph) -> Result<Vec<InputSlot>> {
    let mut inputs: Vec<InputSlot> = Vec::new();
    for node in &ui_graph.nodes {
        if let UiNodeKind::Input(input) = &node.kind {
            inputs.push(
                input
                    .interface_slot(node.input_default.as_ref())
                    .map_err(at_node(node))?,
            );
        }
    }
    sort_in_interface_order(&mut inputs, |input| (input.label(), &input.contract.id));
    Ok(inputs)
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
/// with the whole scene: a rule, a Table of particles or a pack, which have no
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
        UiNodeKind::Scene(call) => {
            packed_scene(scenes, call.scene).is_some()
                || draws_particles(ui_graph, scenes, index, call.scene)
        }
        UiNodeKind::Input(_)
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::Value(_) => false,
    })
}

/// The UiNodes of the particle scene `ui_graph` a filter may name as its
/// sources (`ParticleFilter::sources`), enabled or not: its Tables of
/// particles, its spawner rules, and its packs holding any, each one source.
pub fn particle_sources(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    rules: &ParticleRules,
) -> Vec<NodeId> {
    (ui_graph.nodes.iter())
        .filter(|node| match &node.kind {
            UiNodeKind::TableOfParticles(_) => true,
            UiNodeKind::Rule(call) => spawns(rules, call.entry),
            UiNodeKind::Scene(call) => packed_scene(scenes, call.scene).is_some_and(|scene| {
                !ParticleSystemUiNodes::of(scene.parts())
                    .source_ids()
                    .is_empty()
            }),
            UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_) => false,
        })
        .map(|node| node.id)
        .collect()
}

/// Whether a UiNode of `kind`, in a particle scene of `rules` placing
/// `scenes`, takes a filter: a rule spawning nothing - a spawner has no
/// particle to test yet - a pack, its filter applying to all its rules, or a
/// renderer of particles, which draws only the particles passing it while it
/// draws the scene's.
pub fn takes_a_filter(kind: &UiNodeKind, scenes: &CallableScenes, rules: &ParticleRules) -> bool {
    match kind {
        UiNodeKind::Rule(call) => !spawns(rules, call.entry),
        UiNodeKind::Scene(call) => {
            packed_scene(scenes, call.scene).is_some()
                || (scenes.interface(call.scene))
                    .and_then(|interface| renderer_table_input(interface))
                    .is_some()
        }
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

/// Whether a particle scene of UiNodes of `kinds`, placing `scenes`, makes no
/// particles yet: no rule, no Table of particles and no pack, a scene being
/// built, which gives nothing to show.
pub fn makes_no_particles<'a>(
    kinds: impl IntoIterator<Item = &'a UiNodeKind>,
    scenes: &CallableScenes,
) -> bool {
    !(kinds.into_iter()).any(|kind| match kind {
        UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) => true,
        UiNodeKind::Scene(call) => packed_scene(scenes, call.scene).is_some(),
        UiNodeKind::Input(_)
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::Value(_) => false,
    })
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
/// in conflict (`DtnParticleSystem::conflicts`), naming their UiNodes - a
/// pack's as the pack.
fn particle_system(
    parts: ParticleSceneParts,
    system_nodes: &ParticleSystemUiNodes,
) -> Result<DtnParticleSystem> {
    let sources = system_nodes.sources();
    let conflicts = DtnParticleSystem::conflicts(parts.dimension, &sources)?;
    if let Some(conflict) = conflicts.first() {
        return Err(match system_nodes.between_ui_nodes(conflict) {
            Some(between) => conflict_error(parts.ui_graph, &between),
            None => conflict_within_a_pack(parts.ui_graph, system_nodes, conflict),
        });
    }
    let mut system = DtnParticleSystem::new(parts.dimension, sources, MinRateFrom::Input)?;
    system.label = Some(PARTICLES_OUTPUT.to_owned());
    Ok(system)
}

/// The user's error `conflict`, between the rules of one pack of
/// `system_nodes`, is: its scene's to resolve, which the editor does as the
/// conflict arises there, so what reaches here is what two sessions merged.
fn conflict_within_a_pack(
    ui_graph: &UiGraph,
    system_nodes: &ParticleSystemUiNodes,
    conflict: &Conflict,
) -> Error {
    let first = match conflict {
        Conflict::TwoSets { writers, .. } => writers.first().map(|writer| match writer {
            Writer::Column(id) | Writer::Rule(id, _) => *id,
        }),
        Conflict::WithPopulation { population, .. } => Some(*population),
        Conflict::TwoPopulations(populations) => populations.first().copied(),
    };
    let pack = (first.and_then(|id| system_nodes.owner_of(id)))
        .and_then(|pack| ui_graph.nodes.iter().find(|node| node.id == pack));
    let error = user_error!("the particle scene it places has rules in conflict")
        .fix("open that scene: placing a rule there again resolves its conflicts");
    match pack {
        Some(node) => at_node(node)(error),
        None => error,
    }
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

//// What a particle scene takes and gives: an input per Input UiNode, in
/// [`sort_in_interface_order`], then its minimum rate ([`MIN_RATE_INPUT`]),
/// then the inherited roles its system and the UiNodes its rules, its
/// population, its Table spawners, its packs and its renderer read; its
/// particle Table out (and for a pool, its deaths Table and the event of its
/// finishing), then its renderers' images, added. A user
/// error on a scene whose system does not plan (rules in conflict, a pool
/// with no spawner).
pub(crate) fn particle_scene_interface(parts: ParticleSceneParts) -> Result<Interface> {
    let mut inputs = input_slots(parts.ui_graph)?;
    let system_nodes = ParticleSystemUiNodes::of(parts).verified()?;
    let system = particle_system(parts, &system_nodes)?;
    inputs.push(min_rate_slot()?);
    let mut outputs = system.readable_outputs();
    // A pack's roles are those of the scene it places, among `roles`.
    let mut roles = inherited_roles(parts.ui_graph, parts.scenes, &system_nodes.all())?;
    let renderers = system_nodes.placed_renderers();
    // A placed renderer's roles are its UiNode's, among `roles`.
    let renderer_roles: Vec<InheritedRole> = if renderers.is_empty() {
        let interface = default_particle_renderer().interface()?;
        let (_, image) =
            image_output(&interface).internal_context("a renderer outputs no image")?;
        outputs.push(renamed_image(image)?);
        (interface.inputs.iter())
            .filter_map(|input| input.contract.role.as_ref()?.inherited().cloned())
            .collect()
    } else {
        // Its renderers' images added into one: the first's alone as it is, several's in
        // the light they add up to, with premultiplied alpha (`DtnAddedImages`).
        let mut images = (renderers.iter())
            .map(|(parts, index)| renderer_image(*parts, *index))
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
    };
    let system_roles: Vec<InheritedRole> = (system.input_pins().iter())
        .filter_map(|pin| pin.role()?.inherited().cloned())
        .collect();
    for role in system_roles
        .into_iter()
        .chain(rules_roles(&system_nodes)?)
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

/// The inherited roles the rules read themselves, its packs' included: the
/// render size, of an image input nothing is wired into, which the lowering
/// plugs with an image of that size.
// TODO(Particles) covered by no test until a rule declares an image input.
fn rules_roles(system_nodes: &ParticleSystemUiNodes) -> Result<Vec<InheritedRole>> {
    let parts = system_nodes.parts;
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
    for pack in &system_nodes.packs {
        let roles = rules_roles(&pack.system)?;
        if !roles.is_empty() {
            return Ok(roles);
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
    (rule.inputs(dimension))
        .ok_or_else(|| {
            user_error!(
                "its rule does not compile in a {} particle scene",
                dimension.label()
            )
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
/// input says, its packs' rules included; `None` when none asks. A rule left
/// out of it asks for nothing.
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
    highest_min_rate((system_nodes.all_rules().into_iter()).map(|instance| instance.rule.as_ref()))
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
    let mut system = particle_system(parts, &system_nodes)?;
    system.min_rate_input()?.connect(min_rate);
    let (mut graph, level, mut warnings) = lower_level(&system_nodes, graph, inputs, &mut system)?;
    plug_unwired_rule_inputs(&system_nodes, &mut graph, &mut system)?;
    for (spawner, warning) in system.left_out_columns() {
        let owner = (system_nodes.owner_of(spawner))
            .and_then(|owner| ui_graph.nodes.iter().find(|node| node.id == owner))
            .internal_context("a Table spawner leaving columns out is no UiNode's")?;
        warnings.push(at_node(owner)(warning));
    }
    let drawn_ids: Vec<SlotId> = (0..system_nodes.sources().renderer_filters.len())
        .map(|index| Ok(system.drawn_output(index)?.0))
        .collect::<Result<_>>()?;
    let system_outputs = graph.add_node(system);
    let particles = system_outputs.output_pin_named(PARTICLES_OUTPUT)?;
    let mut drawn = (drawn_ids.iter()).map(|id| system_outputs.output_pin_named(id.as_str()));
    let mut outputs: Vec<(SlotId, OutputPin<TypedAtConstruction>)> = (system_outputs.iter())
        .map(|(name, producer)| Ok((SlotId::new(name)?, producer.clone())))
        .collect::<Result<_>>()?;
    let mut images = Vec::new();
    warnings.extend(place_renderers(
        &system_nodes,
        &level,
        &mut graph,
        &particles,
        &mut drawn,
        &mut images,
    )?);
    let image = match images.is_empty() {
        true => place_implicit_renderer(&mut graph, particles)?,
        false => added_images(&mut graph, images)?,
    };
    outputs.push((SlotId::new(IMAGE_OUTPUT)?, image));
    Ok(LoweredParticles {
        graph,
        outputs,
        warnings,
    })
}

/// What lowering the UiNodes of one scene of a system built: the outputs of each, its renderers'
/// to draw with once the system is built, and the same for each of its packs.
struct LoweredLevel {
    producers: HashMap<UiNodeIndex, OutputPins>,
    packs: Vec<LoweredLevel>,
}

/// The UiNodes `system_nodes`' system reads into `graph`, its Input UiNodes giving what `inputs`
/// says, and what is wired into its rules, its population and its Table spawners into `system`'s
/// inputs - its packs' too, each pack's Input UiNodes giving what is wired into the pack. Also
/// the warnings of its UiNodes, each a pack's named by the pack.
fn lower_level(
    system_nodes: &ParticleSystemUiNodes,
    graph: DataGraph,
    inputs: &InputsFrom,
    system: &mut DtnParticleSystem,
) -> Result<(DataGraph, LoweredLevel, Vec<Error>)> {
    let parts = system_nodes.parts;
    let ui_graph = parts.ui_graph;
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
    for (index, instance) in &system_nodes.rules {
        let node = node_at(ui_graph, *index)?;
        let warned =
            connect_rule_inputs(parts, &mut graph, &producers, system, *index, instance.id)
                .map_err(at_node(node))?;
        warnings.extend(warned.into_iter().map(at_node(node)));
    }
    let mut packs = Vec::new();
    for pack in &system_nodes.packs {
        let node = node_at(ui_graph, pack.ui_node)?;
        let (parameters, warned) =
            pack_parameters(parts, &mut graph, &producers, pack.ui_node).map_err(at_node(node))?;
        warnings.extend(warned.into_iter().map(at_node(node)));
        let (lowered, level, warned) = lower_level(
            &pack.system,
            graph,
            &InputsFrom::Parameters(parameters),
            system,
        )
        .map_err(at_node(node))?;
        graph = lowered;
        warnings.extend(warned.into_iter().map(at_node(node)));
        packs.push(level);
    }
    Ok((graph, LoweredLevel { producers, packs }, warnings))
}

/// What each Input UiNode of the particle scene the pack UiNode at `index` of `parts` places
/// gives, by its id: what is wired into the pack's input of that id, else what is set on it, as
/// any UiNode's unwired input (an image transparent). Also the warnings of its wires.
fn pack_parameters(
    parts: ParticleSceneParts,
    graph: &mut DataGraph,
    producers: &HashMap<UiNodeIndex, OutputPins>,
    index: UiNodeIndex,
) -> Result<(BTreeMap<SlotId, OutputPin<TypedAtConstruction>>, Vec<Error>)> {
    let node = node_at(parts.ui_graph, index)?;
    let pins = (node.kind.scene())
        .and_then(|scene| packed_scene(parts.scenes, scene))
        .internal_context("a pack places no particle scene")?
        .pack_pins()?;
    let wired = wires_into(parts.ui_graph, parts.scenes, graph, producers, index)?;
    if let Some(path) = (wired.keys()).find(|path| {
        !path.member.is_root()
            || !(pins.inputs.iter())
                .any(|input| input.contract.id == path.slot && input.contract.takes_a_wire())
    }) {
        return Err(user_error!("it has no input '{path}' a wire plugs into").fix(
            "its scene no longer declares that input: move the wire to another input, or remove it",
        ));
    }
    let mut parameters = BTreeMap::new();
    let mut warnings = Vec::new();
    for input in (pins.inputs.iter()).filter(|input| !input.contract.compile_time) {
        let path = SlotPath::of_slot(input.contract.id.clone());
        let slot_type = input.contract.slot_type();
        let producer = match wired.get(&path) {
            Some(wire) => {
                let target = Target {
                    slot_type: &slot_type,
                    contract: Some(&input.contract),
                    accepts: None,
                };
                let (producer, warning) = converted_producer(graph, wire, &target, &path)?;
                warnings.extend(warning);
                producer
            }
            None if slot_type.is_image() => unwired_image(graph).into_output_pin(),
            None => {
                let default = (input.default.clone()).ok_or_else(|| {
                    user_error!("nothing is wired into '{}'", input.label())
                        .fix("wire into it what the scene it places takes")
                })?;
                let declaration = EntryDeclaration {
                    data_type: DataType::Slot(slot_type.clone()),
                    label: input.label().to_owned(),
                    default,
                };
                let key = ValueKey::UnwiredNodeInput {
                    scene: parts.ui_graph.scene,
                    node: node.id,
                    slot: path,
                };
                graph
                    .add_node(DtnStoredReadDyn::new(key, declaration))
                    .into_output_pin()
            }
        };
        parameters.insert(input.contract.id.clone(), producer);
    }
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
    let origins = system_nodes.rule_origins();
    let owners: HashMap<String, (NodeId, SlotId)> = (system.input_pins().iter())
        .filter_map(|pin| {
            let (rule, slot) = system.rule_of_input(pin.name())?;
            Some((pin.name().to_owned(), (rule, slot.clone())))
        })
        .collect();
    plug_unwired_image_inputs_with(graph, system, |graph, _| unwired_image(graph))?;
    plug_unwired_value_inputs_with_stored_reads(graph, system, |pin| {
        let (rule, slot) = owners.get(pin).with_internal_context(|| {
            format!("the particle system's input '{pin}' is no rule's")
        })?;
        let (scene, node) = origins
            .get(rule)
            .with_internal_context(|| format!("the rule {rule} is no UiNode's"))?;
        Ok(ValueKey::UnwiredNodeInput {
            scene: *scene,
            node: *node,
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
    rule: NodeId,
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

/// The renderers of `system_nodes` into `graph`, its packs' brought along, each drawing
/// `particles`, or a filtered one the next of `drawn` - in the order the system's sources list
/// their filters: their images, pushed to `images`, and their warnings, each a pack's named by
/// the pack. `level` is what lowering their scenes built.
fn place_renderers(
    system_nodes: &ParticleSystemUiNodes,
    level: &LoweredLevel,
    graph: &mut DataGraph,
    particles: &OutputPin<TypedAtConstruction>,
    drawn: &mut impl Iterator<Item = Result<OutputPin<TypedAtConstruction>>>,
    images: &mut Vec<OutputPin<TypedAtConstruction>>,
) -> Result<Vec<Error>> {
    let parts = system_nodes.parts;
    let mut warnings = Vec::new();
    for index in &system_nodes.renderers {
        let filtered =
            (system_nodes.filtered_renderers.iter()).any(|(filtered, _)| filtered == index);
        let drawn_particles = match filtered {
            true => drawn
                .next()
                .internal_context("a filtered renderer without its drawn Table")??,
            false => particles.clone(),
        };
        let node = node_at(parts.ui_graph, *index)?;
        let (image, warned) =
            place_renderer(parts, graph, &level.producers, *index, drawn_particles)
                .map_err(at_node(node))?;
        warnings.extend(warned.into_iter().map(at_node(node)));
        images.push(image);
    }
    for (pack, lowered) in system_nodes.packs.iter().zip(&level.packs) {
        let node = node_at(parts.ui_graph, pack.ui_node)?;
        let warned = place_renderers(&pack.system, lowered, graph, particles, drawn, images)
            .map_err(at_node(node))?;
        warnings.extend(warned.into_iter().map(at_node(node)));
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

    const PACK: SceneId = SceneId::from_raw(20);

    /// `scenes` and the particle scene `PACK` of UiNodes of `kinds`, made against them.
    fn with_pack(
        mut scenes: CallableScenes,
        scene: SceneId,
        kinds: Vec<UiNodeKind>,
    ) -> CallableScenes {
        let pack = ParticleScene::new(
            UiGraph::of_kinds(scene, kinds),
            Dimension::Two,
            scenes.clone(),
            rules(),
        );
        let hashes = SceneHashes::of_whole_source(20);
        scenes.insert_keeping_compiles(CallableScene::from_source(PACK, "pack", hashes, pack));
        scenes
    }

    fn system_nodes<'a>(
        ui_graph: &'a UiGraph,
        scenes: &'a CallableScenes,
        rules: &'a ParticleRules,
    ) -> ParticleSystemUiNodes<'a> {
        ParticleSystemUiNodes::of(ParticleSceneParts {
            ui_graph,
            scenes,
            rules,
            dimension: Dimension::Two,
        })
    }

    /// A particle scene placed twice in another inlines its rules twice, each placement under
    /// ids of its own, which a relabel keeps; the host takes its rules' minimum rate, and its
    /// preview compiles.
    #[test]
    fn a_pack_s_ids_differ_between_placements_and_stay_across_a_relabel() {
        let (scenes, rules) = (
            with_pack(
                scenes(),
                PACK,
                vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })],
            ),
            rules(),
        );
        let mut ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let ids = |ui_graph: &UiGraph| -> Vec<NodeId> {
            (system_nodes(ui_graph, &scenes, &rules)
                .sources()
                .rules
                .iter())
            .map(|instance| instance.id)
            .collect()
        };
        let placed = ids(&ui_graph);
        assert_eq!(placed.len(), 2);
        assert_ne!(placed[0], placed[1]);
        assert!(
            !placed.contains(&NodeId::new(0, 1)),
            "namespaced, not the inner id"
        );
        for node in &mut ui_graph.nodes {
            node.instance_label = format!("{} renamed", node.instance_label);
        }
        assert_eq!(ids(&ui_graph), placed);
        assert_eq!(
            particle_rules_min_rate(&ui_graph, &scenes, &rules, Dimension::Two),
            Some(FrequencyValue(60.0))
        );
        let (graph, warnings) =
            build_particle_preview_graph(&ui_graph, &scenes, &rules, Dimension::Two).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        compile(graph);
    }

    /// A pack placing the scene holding it - here through another pack - is the user's error,
    /// on the pack UiNode of the scene compiled.
    #[test]
    fn a_pack_placing_its_host_is_refused() {
        let rules = rules();
        // The host's scene, as a scene placed in the pack would have it.
        let mut scenes = scenes();
        let host = ParticleScene::new(
            graph(vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })]),
            Dimension::Two,
            scenes.clone(),
            rules.clone(),
        );
        let hashes = SceneHashes::of_whole_source(10);
        scenes.insert_keeping_compiles(CallableScene::from_source(SCENE, "host", hashes, host));
        let scenes = with_pack(scenes, PACK, vec![UiNodeKind::Scene(SceneCall::new(SCENE))]);
        let ui_graph = graph(vec![
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let error = particle_scene_interface(ParticleSceneParts {
            ui_graph: &ui_graph,
            scenes: &scenes,
            rules: &rules,
            dimension: Dimension::Two,
        })
        .unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert_eq!(
            error.find_all::<NodeId>().last().copied(),
            Some(&NodeId::new(0, 2))
        );
    }

    /// A pack's pins are a rule's: a toggle per role its rules drive and "include renderers",
    /// no output. Turning a role off turns it off on its rules; "include renderers" brings its
    /// renderers, never its implicit one: a host with none of its own then draws its default.
    #[test]
    fn a_pack_s_toggles_reach_its_rules_and_renderers() {
        let rules = rules();
        let scenes = with_pack(
            scenes(),
            PACK,
            vec![
                UiNodeKind::Rule(RuleCall { entry: SPRAY }),
                UiNodeKind::Scene(SceneCall::new(SPRITES)),
            ],
        );
        let pins = packed_scene(&scenes, PACK).unwrap().pack_pins().unwrap();
        let ids: Vec<&str> = (pins.inputs.iter())
            .map(|input| input.contract.id.as_str())
            .collect();
        assert_eq!(ids, ["drive_velocity", INCLUDE_RENDERERS]);
        assert!(pins.outputs.is_empty());

        let mut ui_graph = graph(vec![UiNodeKind::Scene(SceneCall::new(PACK))]);
        let system = system_nodes(&ui_graph, &scenes, &rules);
        assert_eq!(system.placed_renderers().len(), 1);
        assert!(system.sources().rules[0].undriven.is_empty());

        let off = Value::Bool(BoolValue(false));
        let values = &mut ui_graph.nodes[0].compile_time_values;
        values.insert(drive_toggle_id(ElementRole::Velocity), off.clone());
        values.insert(include_renderers_id(), off);
        let system = system_nodes(&ui_graph, &scenes, &rules);
        assert!(system.placed_renderers().is_empty());
        assert!(
            system.sources().rules[0]
                .undriven
                .contains(&ElementRole::Velocity)
        );
        let (graph, warnings) =
            build_particle_preview_graph(&ui_graph, &scenes, &rules, Dimension::Two).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        compile(graph);
    }

    /// A pack's filter applies to its rules on top of their own; a filter of the host naming
    /// the pack names the sources inside it.
    #[test]
    fn a_pack_counts_as_one_source_and_filters_its_rules() {
        const PUSH: RuleId = RuleId::from_raw(15);
        let push = ParticleRuleText {
            text: "```json5\n{}\n```\n```wgsl\nstruct ForceOut { force: Vec }\nfn force() -> ForceOut { return ForceOut(Vec()); }\n```\n".to_owned(),
        };
        let mut rules = rules();
        rules.insert(PUSH, Ok(Arc::new(push.reflect().unwrap())));
        let mut scenes = scenes();
        let pack = ParticleScene::new(
            UiGraph::of_kinds(
                PACK,
                vec![
                    UiNodeKind::Rule(RuleCall { entry: SPRAY }),
                    UiNodeKind::Rule(RuleCall { entry: PUSH }),
                ],
            ),
            Dimension::Two,
            scenes.clone(),
            rules.clone(),
        );
        let hashes = SceneHashes::of_whole_source(20);
        scenes.insert_keeping_compiles(CallableScene::from_source(PACK, "pack", hashes, pack));
        let mut ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Rule(RuleCall { entry: PUSH }),
        ]);
        ui_graph.nodes[0].filter.condition = Some("age > 1.0".to_owned());
        ui_graph.nodes[2].filter.sources = vec![NodeId::new(0, 1)];
        let system = system_nodes(&ui_graph, &scenes, &rules);
        let sources = system.sources();
        let packed_push = (sources.rules.iter())
            .find(|instance| instance.id == namespaced(NodeId::new(0, 2), NodeId::new(0, 1)))
            .unwrap();
        assert_eq!(packed_push.filter.condition.as_deref(), Some("age > 1.0"));
        let host_push = (sources.rules.iter())
            .find(|instance| instance.id == NodeId::new(0, 3))
            .unwrap();
        assert_eq!(
            host_push.filter.sources,
            [namespaced(NodeId::new(0, 1), NodeId::new(0, 1))]
        );
        let (graph, _) =
            build_particle_preview_graph(&ui_graph, &scenes, &rules, Dimension::Two).unwrap();
        compile(graph);
    }
}
