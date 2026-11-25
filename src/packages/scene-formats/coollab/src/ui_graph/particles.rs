//! A particle scene's UiGraph lowered (`ParticleScene`): its Rule UiNodes,
//! its population and its Table spawners into one `DtnParticleSystem`, with
//! those of each particle scene placed in it, a pack, inlined (`Pack`),
//! every UiNode they read through the graph lowering, and its renderers - a
//! pack's too - fed the system's particle Table - or a filtered renderer, its
//! Table of the particles passing its filter - their renderer input left
//! unwired and filled implicitly, their images added; or with no renderer
//! placed, the sprite renderer at its defaults, which no UiNode places.

use super::place::{ImplicitInput, PlacedIn, is_wired, place_scene, wired_placement};
use super::wiring::{
    NodeWires, Target, connect_and_plug, converted_producer, unwired_image, wires_into,
};
use super::{InputsFrom, UiGraph, UiNode, UiNodeIndex, lower, node_at, upstream_of};
use crate::built_in::default_particle_renderer;
use crate::graph_scene::{inherited_roles, input_slots, wired_type};
use crate::particle_scene::{ParticleRules, ParticleScene, ParticleScenes};
use crate::ui_node_kind::graph_ui_node_pin_id;
use crate::{AuthoredSceneKind, RuleId, TableUse, UiNodeKind};
use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use compiler::image::{ADDED_LIGHT_ENCODING, DtnAddedImages};
use compiler::ir::{DtnConstant, argument_pin};
use compiler::particles::{
    AttributeKey, Conflict, Dimension, DtnParticleSystem, MinRateFrom, ParticleFilter,
    ParticlePopulation, ParticleRuleInstance, ParticleSources, ParticleTableSpawner, ReflectedRule,
    compile_time_toggle, drive_toggle, drive_toggle_id, highest_min_rate, toggle_is_off,
};
use compiler::pin::{
    InputPin, InputPinGroup, InputPinView, IntoOutputPin, OutputPin, OutputPins,
    TypedAtConstruction,
};
use compiler::plug_unwired_value_inputs_with_stored_reads;
use compiler::{plug_unwired_image_inputs_with, plug_unwired_value_inputs_with_constants};
use runtime::operations::prelude::{DtyColorImage, DtyFrequency};
use runtime::{NodeId, UiNodePath, ValueKey};
use scene_format::{CallableScenes, SceneId};
use slots::prelude::{FrequencyValue, Value};
use slots::{
    Accepts, Archetype, ArchetypePart, Domain, EditingSpec, ElementRole, Encoding, FloatWidth,
    InheritedRole, InputSlot, InputSlotContract, Interface, OutputContent, OutputSlot, Produces,
    Shape, SimpleType, SlotId, SlotPath, SlotType, Table, TypeKind, refused_wire_into_value_only,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use strum::IntoEnumIterator;
use utils::{
    Error, OptionExt, Result, ResultExt, first_per_key, internal_error, unsupported_error,
    user_error,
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

/// The spelling of the id of a pack's compile-time toggle bringing its renderers into its host.
pub const INCLUDE_RENDERERS: &str = "include_renderers";

/// The id of a pack's compile-time toggle bringing its renderers into its host.
pub fn include_renderers_id() -> SlotId {
    SlotId::normalized_from(INCLUDE_RENDERERS)
}

/// A particle scene, as its lowering reads it.
#[derive(Clone, Copy)]
pub struct ParticleSceneParts<'a> {
    pub ui_graph: &'a UiGraph,
    pub scenes: &'a CallableScenes,
    pub rules: &'a ParticleRules,
    /// The particle scenes its UiNodes place, each a pack.
    pub packs: &'a ParticleScenes,
    pub dimension: Dimension,
}

impl<'a> ParticleSceneParts<'a> {
    /// What a UiNode of `kind` is to its system.
    pub fn role_of(&self, kind: &UiNodeKind) -> ParticleRole<&'a ParticleScene> {
        particle_role(kind, self.scenes, self.rules, self.packs)
    }
}

//// What a UiNode is to the system of the particle scene it is placed in ([`particle_role`]). A
/// pack holds the scene it places, `Scene`, or nothing once [`Self::without_scene`] drops it.
#[derive(Clone, Debug)]
pub enum ParticleRole<Scene = ()> {
    /// It places the rule `entry`, a spawner when it spawns particles - not one that does not
    /// load.
    Rule { entry: RuleId, spawns: bool },
    /// "Particles from Table".
    Population,
    /// "Spawn from Table".
    TableSpawner,
    /// It places a particle scene, inlined into its system (`Pack`).
    Pack(Scene),
    /// It places a scene drawing the Table of its input `particles`, which the particle scene
    /// fills with its particles while no wire feeds it ([`renderer_table_input`]).
    Renderer { particles: SlotId },
    /// It places a scene that does not load, or is missing, for the reason it holds: a pack, a
    /// renderer or any other, no one can tell.
    Unloaded(Error),
    /// Any other UiNode: one its system reads, or one reading what it gives.
    Ordinary,
}

impl<Scene> ParticleRole<Scene> {
    /// It, the scene a pack places left out.
    pub fn without_scene(self) -> ParticleRole {
        match self {
            ParticleRole::Rule { entry, spawns } => ParticleRole::Rule { entry, spawns },
            ParticleRole::Population => ParticleRole::Population,
            ParticleRole::TableSpawner => ParticleRole::TableSpawner,
            ParticleRole::Pack(_) => ParticleRole::Pack(()),
            ParticleRole::Renderer { particles } => ParticleRole::Renderer { particles },
            ParticleRole::Unloaded(error) => ParticleRole::Unloaded(error),
            ParticleRole::Ordinary => ParticleRole::Ordinary,
        }
    }

    /// Whether it makes or steps the particles: a rule, a Table of particles or a pack. Only
    /// such a UiNode may be disabled, wins the conflicts a change placing it brings, and makes
    /// its particle scene make something.
    pub fn is_system_part(&self) -> bool {
        match self {
            ParticleRole::Rule { .. }
            | ParticleRole::Population
            | ParticleRole::TableSpawner
            | ParticleRole::Pack(_) => true,
            ParticleRole::Renderer { .. } | ParticleRole::Unloaded(_) | ParticleRole::Ordinary => {
                false
            }
        }
    }

    /// Whether it takes a filter: a rule spawning nothing - a spawner has no particle to test
    /// yet - a pack, its filter applying to all its rules and renderers, or a renderer, which
    /// draws only the particles passing it while it draws the scene's.
    pub fn takes_a_filter(&self) -> bool {
        match self {
            ParticleRole::Rule { spawns, .. } => !spawns,
            ParticleRole::Pack(_) | ParticleRole::Renderer { .. } => true,
            ParticleRole::Population
            | ParticleRole::TableSpawner
            | ParticleRole::Unloaded(_)
            | ParticleRole::Ordinary => false,
        }
    }

    /// Whether a filter on it is left alone: one it takes ([`Self::takes_a_filter`]), or one on
    /// a scene that does not load, which may be a pack or a renderer. Any other is cleared by
    /// the editor, and refused by the lowering.
    pub fn may_hold_a_filter(&self) -> bool {
        match self {
            ParticleRole::Unloaded(_) => true,
            ParticleRole::Rule { .. }
            | ParticleRole::Population
            | ParticleRole::TableSpawner
            | ParticleRole::Pack(_)
            | ParticleRole::Renderer { .. }
            | ParticleRole::Ordinary => self.takes_a_filter(),
        }
    }

    /// Whether it spawns particles itself - a spawner rule, a population or a Table spawner -
    /// rather than through the members of a pack.
    pub fn spawns_particles(&self) -> bool {
        match self {
            ParticleRole::Rule { spawns, .. } => *spawns,
            ParticleRole::Population | ParticleRole::TableSpawner => true,
            ParticleRole::Pack(_)
            | ParticleRole::Renderer { .. }
            | ParticleRole::Unloaded(_)
            | ParticleRole::Ordinary => false,
        }
    }

    /// Whether it has `drive_<role>` toggles turning off a role on its rules: a rule or a pack.
    pub fn has_drive_toggles(&self) -> bool {
        match self {
            ParticleRole::Rule { .. } | ParticleRole::Pack(_) => true,
            ParticleRole::Population
            | ParticleRole::TableSpawner
            | ParticleRole::Renderer { .. }
            | ParticleRole::Unloaded(_)
            | ParticleRole::Ordinary => false,
        }
    }
}

impl ParticleRole<&ParticleScene> {
    /// Whether a filter may name it as a source (`ParticleFilter::sources`): a Table of
    /// particles, a spawner rule, or a pack holding any, one source.
    fn is_source(&self) -> bool {
        match self {
            ParticleRole::Pack(scene) => scene.holds_sources(),
            ParticleRole::Rule { .. }
            | ParticleRole::Population
            | ParticleRole::TableSpawner
            | ParticleRole::Renderer { .. }
            | ParticleRole::Unloaded(_)
            | ParticleRole::Ordinary => self.spawns_particles(),
        }
    }
}

/// What a UiNode of `kind` is to the system of a particle scene placing the scenes of `scenes`,
/// the rules of `rules` and the particle scenes of `packs`: the one place telling a pack, a
/// renderer and a spawner from the other UiNodes.
pub fn particle_role<'a>(
    kind: &UiNodeKind,
    scenes: &CallableScenes,
    rules: &ParticleRules,
    packs: &'a ParticleScenes,
) -> ParticleRole<&'a ParticleScene> {
    match kind {
        UiNodeKind::Rule(call) => ParticleRole::Rule {
            entry: call.entry,
            spawns: (rules.get(&call.entry))
                .and_then(|rule| rule.as_ref().ok())
                .is_some_and(|rule| rule.is_spawner()),
        },
        UiNodeKind::TableOfParticles(declaration) => match declaration.table_use {
            TableUse::Population => ParticleRole::Population,
            TableUse::Spawner => ParticleRole::TableSpawner,
        },
        UiNodeKind::Scene(call) => match packs.get(&call.scene) {
            Some(scene) => ParticleRole::Pack(scene),
            None => match scenes.get(call.scene).and_then(|scene| scene.interface()) {
                Err(error) => ParticleRole::Unloaded(error),
                Ok(interface) => match renderer_table_input(interface) {
                    Some(input) => ParticleRole::Renderer {
                        particles: input.contract.id.clone(),
                    },
                    None => ParticleRole::Ordinary,
                },
            },
        },
        UiNodeKind::Input(_)
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::Value(_) => ParticleRole::Ordinary,
    }
}

// The one answer to which UiNodes form a particle scene's system, the enabled ones - its own
/// and, flattened, those of each pack inlining a particle scene placed in it - and what keeps a
/// UiNode out of it, naming that UiNode. Its lowering refuses on the first error; its conflicts'
/// resolution and its hints read what is left.
pub(crate) struct ParticleSystemUiNodes<'a> {
    /// The scene compiled.
    pub parts: ParticleSceneParts<'a>,
    /// Its rules, each instanced, its populations, its Table spawners, each with its Table, and
    /// its renderers, its packs' at every depth included.
    pub members: Vec<Member<'a>>,
    /// Its packs at every depth, each after the pack holding it.
    pub packs: Vec<Pack<'a>>,
    /// A rule that does not load or compile in the scene's dimension, a population or a Table
    /// spawner of no Table, a filter's condition that does not compile, a scene that does not
    /// load, a pack that cannot be inlined.
    pub errors: Vec<Error>,
}

/// A UiNode of a particle system: of the scene compiled, or of one a pack inlines.
pub(crate) struct Member<'a> {
    /// The scene it is a UiNode of.
    pub parts: ParticleSceneParts<'a>,
    pub index: UiNodeIndex,
    /// What its UiNode is to the system: a rule, a Table of particles or a renderer.
    pub role: ParticleRole,
    pub kind: MemberKind,
}

pub(crate) enum MemberKind {
    Rule(ParticleRuleInstance),
    /// At most one plans: two are a conflict (`Conflict::TwoPopulations`). A Table of no column
    /// when what is wired into one is not a Table (its error is in `errors`).
    Population(ParticlePopulation),
    /// A Table of no column when what is wired into one is not a Table (its error is in
    /// `errors`).
    TableSpawner(ParticleTableSpawner),
    Renderer(Renderer),
}

/// A renderer drawing its system's particles.
pub(crate) struct Renderer {
    pub id: UiNodePath,
    pub filter: ParticleFilter,
    /// Which of its system's drawn Tables it draws (`DtnParticleSystem::drawn_output`), when its
    /// filter lets some particles out; `None` while it draws them all.
    pub drawn_table: Option<usize>,
}

/// A particle scene placed in another, its *host*: a `UiNodeKind::Scene` call inlined rather
/// than called, behaving like one rule. Its rules, populations, Table spawners and - while its
/// "include renderers" toggle is on - its renderers join its host's system, their ids starting
/// with its `path`, its own implicit renderer never; each of its toggles turned off turns off
/// that role on every rule of it. Its rules and renderers reach the particles of its own sources
/// only - an Init rule joining their births alone - or with no source of its own, every particle
/// of its host; its filter applies to all of them on top of that, and of their own. The host's
/// mode, capacity, dimension and minimum rate apply.
pub(crate) struct Pack<'a> {
    /// The scene placing it, and its UiNode there.
    pub host: ParticleSceneParts<'a>,
    pub ui_node: UiNodeIndex,
    /// The pack UiNodes leading to its scene, its own last: what its members' ids start with.
    pub path: Vec<NodeId>,
    pub scene: &'a ParticleScene,
    /// Its pins (`ParticleScene::pack_pins`).
    pub pins: &'a Interface,
    /// What spawns particles in it, its own packs' included: what a filter naming it names.
    pub sources: Vec<UiNodePath>,
}

impl Member<'_> {
    pub fn id(&self) -> &UiNodePath {
        match &self.kind {
            MemberKind::Rule(instance) => &instance.id,
            MemberKind::Population(population) => &population.id,
            MemberKind::TableSpawner(spawner) => &spawner.id,
            MemberKind::Renderer(renderer) => &renderer.id,
        }
    }

    pub fn rule(&self) -> Option<&ParticleRuleInstance> {
        match &self.kind {
            MemberKind::Rule(instance) => Some(instance),
            MemberKind::Population(_) | MemberKind::TableSpawner(_) | MemberKind::Renderer(_) => {
                None
            }
        }
    }

    fn rule_mut(&mut self) -> Option<&mut ParticleRuleInstance> {
        match &mut self.kind {
            MemberKind::Rule(instance) => Some(instance),
            MemberKind::Population(_) | MemberKind::TableSpawner(_) | MemberKind::Renderer(_) => {
                None
            }
        }
    }

    /// Its filter, for a member taking one (`ParticleRole::takes_a_filter`).
    fn filter(&self) -> Option<&ParticleFilter> {
        if !self.role.takes_a_filter() {
            return None;
        }
        match &self.kind {
            MemberKind::Rule(instance) => Some(&instance.filter),
            MemberKind::Renderer(renderer) => Some(&renderer.filter),
            MemberKind::Population(_) | MemberKind::TableSpawner(_) => None,
        }
    }

    /// [`Self::filter`], to change.
    fn filter_mut(&mut self) -> Option<&mut ParticleFilter> {
        if !self.role.takes_a_filter() {
            return None;
        }
        match &mut self.kind {
            MemberKind::Rule(instance) => Some(&mut instance.filter),
            MemberKind::Renderer(renderer) => Some(&mut renderer.filter),
            MemberKind::Population(_) | MemberKind::TableSpawner(_) => None,
        }
    }

    /// Whether a filter may name it as a source: it spawns particles.
    fn is_source(&self) -> bool {
        self.role.spawns_particles()
    }

    /// Its filter, `filter` on top of it, for a member taking one ([`Self::filter`]). `false`
    /// when the two pass no particle in common: it is to be left out.
    fn narrow_filter(&mut self, filter: &ParticleFilter) -> bool {
        let Some(own) = self.filter_mut() else {
            return true;
        };
        match filter.and(own) {
            Some(both) => {
                *own = both;
                true
            }
            None => false,
        }
    }
}

impl Pack<'_> {
    /// The pack UiNodes leading to its host's scene.
    pub fn host_path(&self) -> &[NodeId] {
        self.path.split_last().map_or(&[], |(_, host)| host)
    }
}

impl<'a> ParticleSystemUiNodes<'a> {
    pub fn of(parts: ParticleSceneParts<'a>) -> Self {
        let mut system = ParticleSystemUiNodes {
            parts,
            members: Vec::new(),
            packs: Vec::new(),
            errors: Vec::new(),
        };
        system.collect(parts, &[], &[]);
        system.leave_out_uncompilable_filters();
        system.number_drawn_tables();
        system
    }

    /// Adds the UiNodes of `parts` forming its system, inlined by the pack UiNodes `path` into the
    /// scenes `hosts` (both the outermost first; empty for the scene compiled), their filters
    /// read as its system's.
    fn collect(&mut self, parts: ParticleSceneParts<'a>, hosts: &[SceneId], path: &[NodeId]) {
        // Each member's filter, by its index, and each pack's, by its index and that of its
        // first member, as their UiNodes author them.
        let mut authored: Vec<(usize, ParticleFilter<NodeId>)> = Vec::new();
        let mut packs: Vec<(usize, usize, ParticleFilter<NodeId>)> = Vec::new();
        for (index, node) in parts.ui_graph.nodes.iter().enumerate() {
            // Left out, kept with its wiring, whatever it is.
            if !node.enabled {
                continue;
            }
            let index = UiNodeIndex(index);
            let id = UiNodePath::inside(path, node.id);
            let role = parts.role_of(&node.kind);
            // The editor clears a filter its UiNode does not take, a rule become a spawner's.
            if !role.may_hold_a_filter() && !node.filter.lets_every_particle_pass() {
                let error = internal_error!("it holds a filter, which it does not take");
                self.errors.push(at_node(node)(error));
                continue;
            }
            let member_role = role.clone().without_scene();
            let kind = match role {
                ParticleRole::Rule { entry, .. } => match rule_instance(parts, node, entry, id) {
                    Ok(instance) => MemberKind::Rule(instance),
                    Err(error) => {
                        self.errors.push(error);
                        continue;
                    }
                },
                ParticleRole::Population => {
                    match self.wired_particle_table(parts, (index, node), TableUse::Population) {
                        Some(table) => MemberKind::Population(ParticlePopulation { id, table }),
                        None => continue,
                    }
                }
                ParticleRole::TableSpawner => {
                    match self.wired_particle_table(parts, (index, node), TableUse::Spawner) {
                        Some(table) => MemberKind::TableSpawner(ParticleTableSpawner { id, table }),
                        None => continue,
                    }
                }
                ParticleRole::Pack(scene) => {
                    let first_member = self.members.len();
                    if let Some(pack) = self.inline_pack(parts, hosts, path, (index, node), scene)
                        && !node.filter.lets_every_particle_pass()
                    {
                        packs.push((pack, first_member, node.filter.clone()));
                    }
                    continue;
                }
                ParticleRole::Renderer { particles } => {
                    if !draws_particles(parts.ui_graph, index, &particles) {
                        continue;
                    }
                    MemberKind::Renderer(Renderer {
                        id,
                        filter: ParticleFilter::default(),
                        drawn_table: None,
                    })
                }
                // A pack or a renderer, maybe: no one can tell.
                ParticleRole::Unloaded(error) => {
                    self.errors.push(at_node(node)(error));
                    continue;
                }
                ParticleRole::Ordinary => continue,
            };
            if !node.filter.lets_every_particle_pass() {
                authored.push((self.members.len(), node.filter.clone()));
            }
            self.members.push(Member {
                parts,
                index,
                role: member_role,
                kind,
            });
        }
        self.read_authored_filters(path, authored, packs);
    }

    /// The Table wired into the population or Table spawner `node`, at `index` of `parts`, which
    /// the user knows as `table_use`'s name: of no column when what is wired is no Table, its
    /// error kept - still a population or a spawner, which its conflicts count.
    fn wired_particle_table(
        &mut self,
        parts: ParticleSceneParts,
        (index, node): (UiNodeIndex, &UiNode),
        table_use: TableUse,
    ) -> Option<Table> {
        let wired = wired_type(parts.ui_graph, parts.scenes, index, &|_| TypeKind::Color);
        let read = particle_table(table_use.name(), wired).or_else(|error| {
            self.errors.push(at_node(node)(error));
            Table::new(Vec::new(), Vec::new())
        });
        match read {
            Ok(table) => Some(table),
            Err(error) => {
                self.errors.push(error);
                None
            }
        }
    }

    /// Inlines the particle scene `scene`, which `node`, at `index` of `parts`, inlined by the
    /// pack UiNodes `path` into `hosts`, places: its pack's index, or an error naming the UiNode -
    /// its scene's errors included - refusing a scene of another dimension, or among `hosts` or
    /// `parts`: a scene placing itself, directly or through other packs. What a pack reaches:
    /// `295-Particle Packs.md`.
    fn inline_pack(
        &mut self,
        parts: ParticleSceneParts<'a>,
        hosts: &[SceneId],
        path: &[NodeId],
        (index, node): (UiNodeIndex, &UiNode),
        scene: &'a ParticleScene,
    ) -> Option<usize> {
        let inner = scene.parts();
        if inner.dimension != parts.dimension {
            let error = user_error!(
                "it places a {} particle scene in a {} one",
                inner.dimension.label(),
                parts.dimension.label()
            )
            .fix(format!(
                "delete it: only a {} particle scene joins this one",
                parts.dimension.label()
            ));
            self.errors.push(at_node(node)(error));
            return None;
        }
        let mut enclosing: Vec<SceneId> = hosts.to_vec();
        enclosing.push(parts.ui_graph.scene);
        if enclosing.contains(&inner.ui_graph.scene) {
            let error = user_error!("it places a particle scene that places the scene holding it")
                .fix("delete it: no scene runs inside itself");
            self.errors.push(at_node(node)(error));
            return None;
        }
        let pins = match scene.pack_pins() {
            Ok(pins) => pins,
            Err(error) => {
                self.errors.push(at_node(node)(error));
                return None;
            }
        };
        let (first_member, first_pack, first_error) =
            (self.members.len(), self.packs.len(), self.errors.len());
        let mut pack_path = path.to_vec();
        pack_path.push(node.id);
        self.packs.push(Pack {
            host: parts,
            ui_node: index,
            path: pack_path.clone(),
            scene,
            pins,
            sources: Vec::new(),
        });
        self.collect(inner, &enclosing, &pack_path);
        if self.errors.len() > first_error {
            self.members.truncate(first_member);
            self.packs.truncate(first_pack);
            let located = at_node(node);
            for error in &mut self.errors[first_error..] {
                *error = located(error.clone());
            }
            return None;
        }
        let undriven = undriven_roles(&pins.inputs, node);
        let include_renderers = !has_toggle_off(&pins.inputs, node, &include_renderers_id());
        let inlined = &mut self.members[first_member..];
        for instance in inlined.iter_mut().filter_map(Member::rule_mut) {
            instance.undriven.extend(undriven.iter().copied());
        }
        let sources: Vec<UiNodePath> = (inlined.iter())
            .filter(|member| member.is_source())
            .map(|member| member.id().clone())
            .collect();
        // Its rules and renderers reach its own sources' particles only; a pack of no source,
        // rules composed together, every particle of its host, as if placed there.
        if !sources.is_empty() {
            let reach = ParticleFilter {
                sources: sources.clone(),
                condition: None,
            };
            self.narrow_members_from(first_member, &pack_path, &reach);
        }
        if !include_renderers {
            self.members.retain(|member| {
                !(member.id().enclosing().starts_with(&pack_path)
                    && matches!(member.kind, MemberKind::Renderer(_)))
            });
        }
        let pack = self.packs.get_mut(first_pack)?;
        pack.sources = sources;
        Some(first_pack)
    }

    /// Narrows by `filter` the filter of each member from `first` on inlined by the pack UiNodes
    /// `path`, leaving out those it passes no particle of (`Member::narrow_filter`).
    fn narrow_members_from(&mut self, first: usize, path: &[NodeId], filter: &ParticleFilter) {
        let tail = self.members.split_off(first);
        self.members
            .extend(tail.into_iter().filter_map(|mut member| {
                (!member.id().enclosing().starts_with(path) || member.narrow_filter(filter))
                    .then_some(member)
            }));
    }

    /// Reads the filters the UiNodes of the scene inlined by the pack UiNodes `path` author - its
    /// members', `authored`, each by its index, and its packs' filtering some particles out,
    /// `packs`, each by its index and that of its first member - as its system's: a source naming
    /// a pack names the sources inside it, a pack counting as one source, all its own; a pack's
    /// filter applies on top of its members' own.
    fn read_authored_filters(
        &mut self,
        path: &[NodeId],
        authored: Vec<(usize, ParticleFilter<NodeId>)>,
        packs: Vec<(usize, usize, ParticleFilter<NodeId>)>,
    ) {
        let read = |packs_of_scene: &[Pack], filter: &ParticleFilter<NodeId>| {
            let sources = (filter.sources.iter())
                .flat_map(|source| {
                    let pack = (packs_of_scene.iter())
                        .find(|pack| pack.host_path() == path && pack.path.last() == Some(source));
                    match pack {
                        // A pack of no source keeps its own id, which no particle's source is.
                        Some(pack) if !pack.sources.is_empty() => pack.sources.clone(),
                        Some(_) | None => vec![UiNodePath::inside(path, *source)],
                    }
                })
                .collect();
            filter.with_sources(sources)
        };
        for (member, filter) in authored {
            let filter = read(&self.packs, &filter);
            if let Some(own) = self.members.get_mut(member).and_then(Member::filter_mut) {
                *own = filter;
            }
        }
        // The last first: leaving out a pack's members moves those of the packs after it.
        for (pack, first_member, filter) in packs.into_iter().rev() {
            let filter = read(&self.packs, &filter);
            let Some(pack_path) = self.packs.get(pack).map(|pack| pack.path.clone()) else {
                continue;
            };
            self.narrow_members_from(first_member, &pack_path, &filter);
        }
    }

    /// Leaves out each member whose filter's condition does not compile over the roles and the
    /// columns its Table spawners copy into their particles, its error kept.
    fn leave_out_uncompilable_filters(&mut self) {
        let parts = self.parts;
        // A Table whose column does not hold its role copies none: the system refuses it, with
        // the Table's own error, which a filter naming one of its columns would only hide.
        let Ok(columns) = DtnParticleSystem::copied_columns(parts.dimension, &self.sources())
        else {
            return;
        };
        let mut errors = Vec::new();
        self.members.retain(|member| {
            let Some(filter) = member.filter() else {
                return true;
            };
            match filter.verify(&columns, parts.dimension) {
                Ok(()) => true,
                Err(error) => {
                    errors.push(at_member(parts.ui_graph, member)(error));
                    false
                }
            }
        });
        self.errors.extend(errors);
    }

    /// Gives each renderer whose filter lets some particles out the drawn Table it draws, in
    /// order.
    fn number_drawn_tables(&mut self) {
        let mut drawn = 0;
        for member in &mut self.members {
            if let MemberKind::Renderer(renderer) = &mut member.kind
                && !renderer.filter.lets_every_particle_pass()
            {
                renderer.drawn_table = Some(drawn);
                drawn += 1;
            }
        }
    }

    /// The first error keeping a UiNode out, if any.
    fn verify(&self) -> Result<()> {
        match self.errors.first() {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    /// Whether it has a source - a population, a Table spawner or a spawner rule, its packs'
    /// included: what makes a pack placing its scene a source of its host.
    pub fn holds_sources(&self) -> bool {
        self.members.iter().any(Member::is_source)
    }

    /// The highest minimum rate its rules ask for, which it steps at least at, whatever its
    /// minimum rate input says; `None` when none asks. A rule left out of it asks for nothing.
    pub fn rules_min_rate(&self) -> Option<FrequencyValue> {
        highest_min_rate(self.rules().map(|instance| instance.rule.as_ref()))
    }

    /// What makes its system's particles, and steps them.
    pub fn sources(&self) -> ParticleSources {
        let mut sources = ParticleSources::default();
        for member in &self.members {
            match &member.kind {
                MemberKind::Rule(instance) => sources.rules.push(instance.clone()),
                MemberKind::Population(population) => sources.populations.push(population.clone()),
                MemberKind::TableSpawner(spawner) => sources.table_spawners.push(spawner.clone()),
                // In the order of their drawn Tables (`number_drawn_tables`).
                MemberKind::Renderer(renderer) => {
                    if renderer.drawn_table.is_some() {
                        sources.renderer_filters.push(renderer.filter.clone());
                    }
                }
            }
        }
        sources
    }

    pub fn rules(&self) -> impl Iterator<Item = &ParticleRuleInstance> {
        self.members.iter().filter_map(Member::rule)
    }

    pub fn member(&self, id: &UiNodePath) -> Option<&Member<'a>> {
        self.members.iter().find(|member| member.id() == id)
    }

    /// `error`, which its system located on one of its members (a `UiNodePath` attached), located
    /// on that member's UiNode too, and a pack's on the outermost pack: the UiNode of the scene
    /// compiled placing it.
    fn located(&self, error: Error) -> Error {
        let member = (error.find::<UiNodePath>().cloned()).and_then(|id| self.member(&id));
        match member {
            Some(member) => at_member(self.parts.ui_graph, member)(error),
            None => error,
        }
    }

    /// The renderers drawing its particles. None draws with the sprite renderer at its defaults
    /// ([`place_implicit_renderer`]).
    // TODO(Particles) alpha blending composed in any order, once step 11's forward pass brings
    // order-independent transparency: the images' light is added, which only additive renderers
    // draw, and their alphas combine as coverage (`DtnAddedImages`).
    fn renderers(&self) -> impl Iterator<Item = (&Member<'a>, &Renderer)> {
        self.members.iter().filter_map(|member| match &member.kind {
            MemberKind::Renderer(renderer) => Some((member, renderer)),
            MemberKind::Rule(_) | MemberKind::Population(_) | MemberKind::TableSpawner(_) => None,
        })
    }

    /// The UiNodes its system reads of the scene inlined by the pack UiNodes `path`: its members
    /// and its packs.
    fn ui_nodes_read(&self, path: &[NodeId]) -> Vec<UiNodeIndex> {
        (self.members.iter())
            .filter(|member| member.id().enclosing() == path)
            .map(|member| member.index)
            .chain(
                (self.packs.iter())
                    .filter(|pack| pack.host_path() == path)
                    .map(|pack| pack.ui_node),
            )
            .collect()
    }

    /// `conflict`, read at the UiNodes of the scene compiled ([`UiNodePath::outermost`]),
    /// each named once: a pack as one rule. `None` for a conflict within one pack, its own
    /// scene's to resolve.
    pub fn conflict_as_ui_nodes(&self, conflict: &Conflict) -> Option<Conflict<NodeId>> {
        match conflict.map_ids(UiNodePath::outermost) {
            Conflict::TwoPopulations(populations) => {
                let owners = first_per_key(populations, |owner| *owner);
                (owners.len() > 1).then_some(Conflict::TwoPopulations(owners))
            }
            Conflict::WithPopulation {
                population,
                ui_node,
            } => (population != ui_node).then_some(Conflict::WithPopulation {
                population,
                ui_node,
            }),
            Conflict::TwoSets {
                attribute,
                at,
                writers,
            } => {
                let writers = first_per_key(writers, |writer| *writer.id());
                (writers.len() > 1).then_some(Conflict::TwoSets {
                    attribute,
                    at,
                    writers,
                })
            }
        }
    }
}

/// What adds `pack`'s UiNode to an error, and the outermost pack inlining it into the scene
/// `compiled`.
fn at_pack<'n>(compiled: &'n UiGraph, pack: &'n Pack) -> impl Fn(Error) -> Error + 'n {
    at_ui_node_in(compiled, pack.host, pack.ui_node, pack.host_path())
}

/// What adds `member`'s UiNode to an error, and the outermost pack inlining it into the scene
/// `compiled`.
fn at_member<'n>(compiled: &'n UiGraph, member: &'n Member) -> impl Fn(Error) -> Error + 'n {
    at_ui_node_in(
        compiled,
        member.parts,
        member.index,
        &member.id().enclosing(),
    )
}

/// What adds the UiNode at `index` of `parts` to an error, and the outermost of the pack UiNodes
/// `path`, of the scene `compiled`, inlining `parts`: the one the editor locates it at.
fn at_ui_node_in<'n>(
    compiled: &'n UiGraph,
    parts: ParticleSceneParts<'n>,
    index: UiNodeIndex,
    path: &[NodeId],
) -> impl Fn(Error) -> Error + 'n {
    let own = parts.ui_graph.nodes.get(index.0);
    let outermost =
        (path.first()).and_then(|pack| compiled.nodes.iter().find(|node| node.id == *pack));
    move |error| {
        [own, outermost]
            .into_iter()
            .flatten()
            .fold(error, |error, node| at_node(node)(error))
    }
}

/// The pins of a pack placing the particle scene `parts`: those of a rule - the scene's inputs,
/// one `drive_<role>` toggle per role its enabled rules drive, its packs' included (off turns
/// that role off on every one of them), and [`INCLUDE_RENDERERS`]. No output: its particles are
/// its host's. Its minimum rate is not one: the host's applies.
pub(crate) fn pack_pins(system_nodes: &ParticleSystemUiNodes) -> Result<Interface> {
    let parts = system_nodes.parts;
    let mut inputs = input_slots(parts.ui_graph)?;
    let drives = |role: ElementRole| {
        let toggle = drive_toggle_id(role);
        system_nodes.rules().any(|instance| {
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
    let mut include_renderers =
        compile_time_toggle(include_renderers_id(), "Include renderers".to_owned());
    include_renderers.description = Some(
        "Whether the renderers of the particle scene it places draw here too. Its own default renderer never does: with no renderer placed here nor brought by a pack, this scene draws with its own."
            .to_owned(),
    );
    inputs.push(include_renderers);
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

/// The instance of the rule `entry` that `node` places, its system knowing it by `id`, with its
/// toggles: a user error naming the UiNode when the rule does not load, or does not compile in
/// the scene's dimension. Its filter is read apart, once its scene's packs are known
/// (`read_authored_filters`), and verified once the columns its condition may read are
/// (`leave_out_uncompilable_filters`).
fn rule_instance(
    parts: ParticleSceneParts,
    node: &UiNode,
    entry: RuleId,
    id: UiNodePath,
) -> Result<ParticleRuleInstance> {
    let rule = (parts.rules.get(&entry))
        .ok_or_else(|| {
            user_error!("the rule of the node '{}' is gone", node.instance_label)
                .fix("delete the node")
                .attach(node.id)
        })?
        .clone()
        .map_err(at_node(node))?;
    let undriven = undriven_roles(rule_inputs(&rule, node, parts.dimension)?, node);
    Ok(ParticleRuleInstance {
        id,
        undriven,
        filter: ParticleFilter::default(),
        rule,
    })
}

/// The roles whose `drive_<role>` toggle, among `inputs`, `node` has off: a rule's or a pack's.
fn undriven_roles(inputs: &[InputSlot], node: &UiNode) -> HashSet<ElementRole> {
    ElementRole::iter()
        .filter(|role| has_toggle_off(inputs, node, &drive_toggle_id(*role)))
        .collect()
}

/// Whether `node` has off its compile-time toggle `id`, among its `inputs`; not one it lacks.
fn has_toggle_off(inputs: &[InputSlot], node: &UiNode, id: &SlotId) -> bool {
    (inputs.iter())
        .find(|input| input.contract.id == *id)
        .is_some_and(|toggle| toggle_is_off(toggle, node.compile_time_values.get(id)))
}

/// Whether the renderer UiNode at `index` of a particle scene's `ui_graph`,
/// drawing the Table of its input `particles`, draws the scene's particles:
/// while no wire feeds that input. A wired one is an ordinary UiNode,
/// drawing what is wired. See `281-Renderer Archetype.md`.
fn draws_particles(ui_graph: &UiGraph, index: UiNodeIndex, particles: &SlotId) -> bool {
    !is_wired(ui_graph, index, particles)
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

/// Whether the UiNode at `index` of the particle scene `parts` shows only
/// with the whole scene: a rule, a Table of particles or a pack, which have no
/// output, a renderer, drawing the system's particles, or a UiNode reading
/// one.
pub fn shows_only_with_its_particle_scene(parts: ParticleSceneParts, index: UiNodeIndex) -> bool {
    let ui_graph = parts.ui_graph;
    let Ok(upstream) = upstream_of(ui_graph, &[index]) else {
        return false; // A cycle, which the preview of the UiNode reports.
    };
    (upstream
        .iter()
        .filter_map(|index| Some((*index, ui_graph.nodes.get(index.0)?))))
    .any(|(index, node)| match parts.role_of(&node.kind) {
        ParticleRole::Renderer { particles } => draws_particles(ui_graph, index, &particles),
        role => role.is_system_part(),
    })
}

/// The UiNodes of the particle scene `parts` a filter may name as its sources
/// (`ParticleFilter::sources`), enabled or not: its Tables of particles, its
/// spawner rules, and its packs holding any, each one source.
pub(crate) fn particle_sources(parts: ParticleSceneParts) -> Vec<NodeId> {
    (parts.ui_graph.nodes.iter())
        .filter(|node| parts.role_of(&node.kind).is_source())
        .map(|node| node.id)
        .collect()
}

/// Whether a particle scene of UiNodes of `roles` makes no particles yet: no
/// rule, no Table of particles and no pack, a scene being built, which gives
/// nothing to show.
pub fn makes_no_particles<'a, Scene: 'a>(
    roles: impl IntoIterator<Item = &'a ParticleRole<Scene>>,
) -> bool {
    !(roles.into_iter()).any(ParticleRole::is_system_part)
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
    let located = |error| system_nodes.located(error);
    let conflicts = DtnParticleSystem::conflicts(parts.dimension, &sources).map_err(located)?;
    if let Some(conflict) = conflicts.first() {
        return Err(match system_nodes.conflict_as_ui_nodes(conflict) {
            Some(between) => conflict_error(parts.ui_graph, &between),
            None => conflict_within_a_pack(parts.ui_graph, conflict),
        });
    }
    let mut system =
        DtnParticleSystem::new(parts.dimension, sources, MinRateFrom::Input).map_err(located)?;
    system.label = Some(PARTICLES_OUTPUT.to_owned());
    Ok(system)
}

/// The user's error for `conflict`, which lies between the rules of one pack of the scene
/// `ui_graph`: it names the pack and sends the user to its scene. The editor resolves it there as
/// it arises, so only what two sessions merged reaches here.
fn conflict_within_a_pack(ui_graph: &UiGraph, conflict: &Conflict) -> Error {
    let pack = (conflict.ids().first())
        .map(|id| id.outermost())
        .and_then(|pack| ui_graph.nodes.iter().find(|node| node.id == pack));
    let Some(pack) = pack else {
        return internal_error!("a conflict within a pack names no UiNode of its host");
    };
    at_node(pack)(
        user_error!("the particle scene it places has rules in conflict")
            .fix("open that scene: placing a rule there again resolves its conflicts"),
    )
}

/// The user's error `conflict` is, naming the UiNodes in it, each attached.
/// The editor resolves conflicts as they arise (`resolve_particle_conflicts`),
/// so what reaches here is what it cannot: what two sessions merged.
fn conflict_error(ui_graph: &UiGraph, conflict: &Conflict<NodeId>) -> Error {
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
            let ids: Vec<NodeId> = writers.iter().map(|writer| *writer.id()).collect();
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
/// order (`input_slots`), then its minimum rate ([`MIN_RATE_INPUT`]),
/// then the inherited roles its system and the UiNodes its rules, its
/// population, its Table spawners, its packs and its renderer read; its
/// particle Table out (and for a pool, its deaths Table and the event of its
/// finishing), then its renderers' images, added. A user
/// error on a scene whose system does not plan (rules in conflict, a pool
/// with no spawner).
pub(crate) fn particle_scene_interface(system_nodes: &ParticleSystemUiNodes) -> Result<Interface> {
    let parts = system_nodes.parts;
    let mut inputs = input_slots(parts.ui_graph)?;
    system_nodes.verify()?;
    let system = particle_system(parts, system_nodes)?;
    inputs.push(min_rate_slot()?);
    let mut outputs = system.readable_outputs();
    // A pack's roles are those of the scene it places, among `roles`.
    let mut roles = inherited_roles(
        parts.ui_graph,
        parts.scenes,
        &system_nodes.ui_nodes_read(&[]),
    )?;
    let renderers: Vec<&Member> = (system_nodes.renderers())
        .map(|(member, _)| member)
        .collect();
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
            .map(|member| renderer_image(member.parts, member.index))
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
        .chain(rules_roles(system_nodes)?)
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
    for member in &system_nodes.members {
        let (Some(instance), parts, index) = (member.rule(), member.parts, member.index) else {
            continue;
        };
        let node = node_at(parts.ui_graph, index)?;
        let inputs = rule_inputs(&instance.rule, node, parts.dimension)?;
        let unwired_image = inputs.iter().any(|input| {
            input.contract.slot_type().is_image()
                && !is_wired(parts.ui_graph, index, &input.contract.id)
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
/// which its system folds in as a floor (`ParticleScene::rules_min_rate`), so a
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
    let super::Lowered {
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
        let producers = producers_of(producers, &member.id().enclosing())?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::built_in_scenes;
    use crate::ui_graph::UiConnection;
    use crate::ui_graph::tests::{PACK, with_pack, with_pack_of};
    use crate::{BuiltInScene, ParticleRuleText, RuleCall, RuleId, SceneCall};
    use compiler::particles::ColumnOverride;
    use glsl_utils::NAGA_STACK_SIZE;
    use scene_format::{CallableScene, FileOnDisk, SceneHashes, SceneId};
    use slots::Role;
    use slots::prelude::BoolValue;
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
        scene_interface(parts(ui_graph, &scenes(), &rules(), &ParticleScenes::new()))
    }

    fn scene_interface(parts: ParticleSceneParts) -> Result<Interface> {
        particle_scene_interface(&ParticleSystemUiNodes::of(parts))
    }

    /// A 2D particle scene of `ui_graph`, placing `scenes`, `rules` and the particle scenes
    /// `packs`.
    fn parts<'a>(
        ui_graph: &'a UiGraph,
        scenes: &'a CallableScenes,
        rules: &'a ParticleRules,
        packs: &'a ParticleScenes,
    ) -> ParticleSceneParts<'a> {
        ParticleSceneParts {
            ui_graph,
            scenes,
            rules,
            packs,
            dimension: Dimension::Two,
        }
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
            ParticleSystemUiNodes::of(parts(
                &ui_graph,
                &scenes(),
                &rules(),
                &ParticleScenes::new()
            ))
            .rules_min_rate(),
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
        let (graph, warnings) = build_particle_preview_graph(parts(
            &ui_graph,
            &scenes(),
            &rules(),
            &ParticleScenes::new(),
        ))
        .unwrap();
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

        let (graph, warnings) = build_particle_preview_graph(parts(
            &ui_graph,
            &scenes(),
            &rules(),
            &ParticleScenes::new(),
        ))
        .unwrap();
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
        let (scenes, rules, packs) = (scenes(), rules(), ParticleScenes::new());
        let renderers = |ui_graph: &UiGraph| {
            let system = ParticleSystemUiNodes::of(parts(ui_graph, &scenes, &rules, &packs));
            (system.renderers())
                .map(|(member, _)| member.index)
                .collect::<Vec<_>>()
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
            build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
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
        let (graph, warnings) = build_particle_preview_graph(parts(
            &ui_graph,
            &scenes(),
            &rules(),
            &ParticleScenes::new(),
        ))
        .unwrap();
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
        let (graph, warnings) = build_particle_preview_graph(parts(
            &ui_graph,
            &scenes(),
            &rules(),
            &ParticleScenes::new(),
        ))
        .unwrap();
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
        // A rule spawning nothing: a spawner takes no filter.
        const PUSH: RuleId = RuleId::from_raw(15);
        let rules = rules_with(PUSH, PUSH_RULE);
        let mut ui_graph = graph_of_words(vec![
            table_spawner(),
            UiNodeKind::Rule(RuleCall { entry: PUSH }),
            UiNodeKind::Scene(SceneCall::new(SPRITES)),
        ]);
        for index in [2, 3] {
            ui_graph.nodes[index].filter.condition = Some("weight > 1.0".to_owned());
        }
        let (scenes, packs) = (scenes(), ParticleScenes::new());
        let (graph, _) =
            build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
        compile(graph);

        ui_graph.nodes[2].filter.condition = Some("heaviness > 1.0".to_owned());
        let error = scene_interface(parts(&ui_graph, &scenes, &rules, &packs)).unwrap_err();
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

    /// Sets where every newborn starts.
    const INIT_POSITION_RULE: &str = r"
```json5
{}
```
```wgsl
struct InitOut { position: Vec }
fn init() -> InitOut { return InitOut(Vec()); }
```
";

    /// An Init rule setting where particles start writes over the Table's
    /// column of their position: no conflict, and said, never silent.
    #[test]
    fn an_init_rule_overrides_the_population_s_column_and_says_so() {
        const SPHERE: RuleId = RuleId::from_raw(14);
        let rules = rules_with(SPHERE, INIT_POSITION_RULE);
        let ui_graph = graph_of_words(vec![
            population(),
            UiNodeKind::Rule(RuleCall { entry: SPHERE }),
        ]);
        let (scenes, packs) = (scenes(), ParticleScenes::new());
        let parts = parts(&ui_graph, &scenes, &rules, &packs);
        scene_interface(parts).unwrap();
        let overridden = crate::ui_graph::overridden_columns(parts);
        assert_eq!(
            overridden,
            [ColumnOverride {
                ui_node: NodeId::new(0, 2),
                column: SlotId::new("at").unwrap(),
                rule: NodeId::new(0, 3),
            }]
        );
    }

    /// Sets the velocity of every newborn.
    const INIT_VELOCITY_RULE: &str = r"
```json5
{}
```
```wgsl
struct InitOut { velocity: Vec }
fn init() -> InitOut { return InitOut(Vec()); }
```
";

    /// Pushes every particle.
    const PUSH_RULE: &str = r"
```json5
{}
```
```wgsl
struct ForceOut { force: Vec }
fn force() -> ForceOut { return ForceOut(Vec()); }
```
";

    /// `rules()` and the rule of `text`, by `id`.
    fn rules_with(id: RuleId, text: &str) -> ParticleRules {
        let mut rules = rules();
        let rule = ParticleRuleText {
            text: text.to_owned(),
        };
        rules.insert(id, Ok(Arc::new(rule.reflect().unwrap())));
        rules
    }

    /// The id the system knows the UiNode `NodeId::new(0, inner)` of a pack's scene by, inlined
    /// by the pack UiNode `NodeId::new(0, pack)`.
    fn packed(pack: u64, inner: u64) -> UiNodePath {
        UiNodePath::inside(&[NodeId::new(0, pack)], NodeId::new(0, inner))
    }

    /// A particle scene placed twice in another inlines its rules twice, each placement under
    /// ids of its own, which a relabel keeps; the host takes its rules' minimum rate, and its
    /// preview compiles.
    #[test]
    fn a_pack_s_ids_differ_between_placements_and_stay_across_a_relabel() {
        let rules = rules();
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })],
        );
        let mut ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let ids = |ui_graph: &UiGraph| -> Vec<UiNodePath> {
            (ParticleSystemUiNodes::of(parts(ui_graph, &scenes, &rules, &packs)).rules())
                .map(|instance| instance.id.clone())
                .collect()
        };
        let placed = ids(&ui_graph);
        assert_eq!(placed, [packed(1, 1), packed(2, 1)]);
        for node in &mut ui_graph.nodes {
            node.instance_label = format!("{} renamed", node.instance_label);
        }
        assert_eq!(ids(&ui_graph), placed);
        assert_eq!(
            ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs)).rules_min_rate(),
            Some(FrequencyValue(60.0))
        );
        let (graph, warnings) =
            build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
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
        let host = Arc::new(ParticleScene::new(
            graph(vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })]),
            Dimension::Two,
            scenes.clone(),
            rules.clone(),
            ParticleScenes::new(),
        ));
        let hashes = SceneHashes::of_whole_source(10);
        scenes.insert_keeping_compiles(CallableScene::from_shared_source(
            SCENE,
            "host",
            hashes,
            host.clone(),
        ));
        let pack = Arc::new(ParticleScene::new(
            UiGraph::of_kinds(PACK, vec![UiNodeKind::Scene(SceneCall::new(SCENE))]),
            Dimension::Two,
            scenes.clone(),
            rules.clone(),
            ParticleScenes::from([(SCENE, host)]),
        ));
        let hashes = SceneHashes::of_whole_source(20);
        scenes.insert_keeping_compiles(CallableScene::from_shared_source(
            PACK,
            "pack",
            hashes,
            pack.clone(),
        ));
        let packs = ParticleScenes::from([(PACK, pack)]);
        let ui_graph = graph(vec![
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let error = scene_interface(parts(&ui_graph, &scenes, &rules, &packs)).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
        assert_eq!(
            error.find_all::<NodeId>().last().copied(),
            Some(&NodeId::new(0, 2))
        );
    }

    /// A scene placed in a particle scene that does not load - here a cycle the editor found -
    /// is an error on its UiNode, never a UiNode left out: whether it is a pack or a renderer, no
    /// one can tell.
    #[test]
    fn a_scene_that_does_not_load_is_an_error_on_its_ui_node() {
        let mut scenes = scenes();
        scenes.insert_keeping_compiles(CallableScene::unloadable(
            PACK,
            "pack",
            20,
            user_error!("the scene 'pack' places itself").fix("remove one of the nodes"),
        ));
        let ui_graph = graph(vec![
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let error = scene_interface(parts(&ui_graph, &scenes, &rules(), &ParticleScenes::new()))
            .unwrap_err();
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
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![
                UiNodeKind::Rule(RuleCall { entry: SPRAY }),
                UiNodeKind::Scene(SceneCall::new(SPRITES)),
            ],
        );
        let pins = packs[&PACK].pack_pins().unwrap();
        let ids: Vec<&str> = (pins.inputs.iter())
            .map(|input| input.contract.id.as_str())
            .collect();
        assert_eq!(ids, ["drive_velocity", INCLUDE_RENDERERS]);
        assert!(pins.outputs.is_empty());

        let mut ui_graph = graph(vec![UiNodeKind::Scene(SceneCall::new(PACK))]);
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        assert_eq!(system.renderers().count(), 1);
        assert!(system.sources().rules[0].undriven.is_empty());

        let off = Value::Bool(BoolValue(false));
        let values = &mut ui_graph.nodes[0].compile_time_values;
        values.insert(drive_toggle_id(ElementRole::Velocity), off.clone());
        values.insert(include_renderers_id(), off);
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        assert_eq!(system.renderers().count(), 0);
        assert!(
            system.sources().rules[0]
                .undriven
                .contains(&ElementRole::Velocity)
        );
        let (graph, warnings) =
            build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        compile(graph);
    }

    /// A pack's filter applies on top of their own to its rules - but its spawner, which has no
    /// particle to test yet - and to the renderers it brings, which then draw a Table of their
    /// own; a filter of the host naming the pack names the sources inside it.
    #[test]
    fn a_pack_counts_as_one_source_and_filters_its_rules_and_renderers() {
        const PUSH: RuleId = RuleId::from_raw(15);
        let rules = rules_with(PUSH, PUSH_RULE);
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![
                UiNodeKind::Rule(RuleCall { entry: SPRAY }),
                UiNodeKind::Rule(RuleCall { entry: PUSH }),
                UiNodeKind::Scene(SceneCall::new(SPRITES)),
            ],
        );
        let mut ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Rule(RuleCall { entry: PUSH }),
        ]);
        ui_graph.nodes[0].filter.condition = Some("age > 1.0".to_owned());
        ui_graph.nodes[2].filter.sources = vec![NodeId::new(0, 1)];
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        let filter_of = |id: &UiNodePath| {
            (system.rules())
                .find(|instance| instance.id == *id)
                .map(|instance| instance.filter.clone())
                .unwrap()
        };
        assert_eq!(
            filter_of(&packed(1, 2)).condition.as_deref(),
            Some("age > 1.0")
        );
        assert_eq!(filter_of(&packed(1, 1)).condition, None, "a spawner");
        assert_eq!(
            filter_of(&UiNodePath::of_ui_node(NodeId::new(0, 3))).sources,
            [packed(1, 1)]
        );
        let (_, renderer) = system.renderers().next().unwrap();
        assert_eq!(renderer.filter.condition.as_deref(), Some("age > 1.0"));
        assert_eq!(renderer.drawn_table, Some(0));
        let (graph, warnings) =
            build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        compile(graph);
    }

    /// Two stages of one pack and a rule of the host setting the same attribute conflict between
    /// two UiNodes, each named once.
    #[test]
    fn a_conflict_names_a_pack_once() {
        const INIT_VELOCITY: RuleId = RuleId::from_raw(16);
        let rules = rules_with(INIT_VELOCITY, INIT_VELOCITY_RULE);
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![
                UiNodeKind::Rule(RuleCall { entry: SPRAY }),
                UiNodeKind::Rule(RuleCall {
                    entry: INIT_VELOCITY,
                }),
            ],
        );
        let ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Rule(RuleCall {
                entry: INIT_VELOCITY,
            }),
        ]);
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        let conflicts = DtnParticleSystem::conflicts(Dimension::Two, &system.sources()).unwrap();
        let between: Vec<Conflict<NodeId>> = (conflicts.iter())
            .filter_map(|conflict| system.conflict_as_ui_nodes(conflict))
            .collect();
        let Some(Conflict::TwoSets { writers, .. }) = between.first() else {
            panic!("{between:?}");
        };
        let named: Vec<NodeId> = writers.iter().map(|writer| *writer.id()).collect();
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(named.contains(&NodeId::new(0, 1)) && named.contains(&NodeId::new(0, 2)));
    }

    /// An Init rule in a pack holding a spawner joins the births of that spawner only, never
    /// those of the host's spawner.
    #[test]
    fn an_init_rule_in_a_pack_joins_only_its_pack_s_spawner() {
        const INIT_POSITION: RuleId = RuleId::from_raw(16);
        let rules = rules_with(INIT_POSITION, INIT_POSITION_RULE);
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![
                UiNodeKind::Rule(RuleCall { entry: SPRAY }),
                UiNodeKind::Rule(RuleCall {
                    entry: INIT_POSITION,
                }),
            ],
        );
        let ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
        ]);
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        let plan = DtnParticleSystem::plan_of(Dimension::Two, &system.sources()).unwrap();
        let joined_by = |spawner: UiNodePath| {
            (plan.births.iter())
                .find(|birth| *birth.source.id() == spawner)
                .map(|birth| birth.init_order.clone())
                .unwrap()
        };
        assert_eq!(joined_by(packed(1, 1)), [packed(1, 2)]);
        assert!(joined_by(UiNodePath::of_ui_node(NodeId::new(0, 2))).is_empty());
    }

    /// An error its system locates on a member - a rule of the scene, a pack's - is located on
    /// the UiNode placing it in the scene compiled.
    #[test]
    fn an_error_on_a_member_is_located_on_the_ui_node_placing_it() {
        let rules = rules();
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })],
        );
        let ui_graph = graph(vec![
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        let located_at = |id: UiNodePath| {
            let error = system.located(user_error!("a rule's error").attach(id));
            error.find_all::<NodeId>().last().copied().copied()
        };
        assert_eq!(
            located_at(UiNodePath::of_ui_node(NodeId::new(0, 1))),
            Some(NodeId::new(0, 1))
        );
        assert_eq!(located_at(packed(2, 1)), Some(NodeId::new(0, 2)));
    }

    /// Two placements of one pack bring its renderer twice: two calls of call sites of their own,
    /// each kept apart across recompiles and located on its pack UiNode, which compile into one
    /// system.
    #[test]
    fn two_placements_of_a_pack_bring_two_renderer_calls() {
        let rules = rules();
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![
                UiNodeKind::Rule(RuleCall { entry: SPRAY }),
                UiNodeKind::Scene(SceneCall::new(SPRITES)),
            ],
        );
        let ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let (graph, warnings) =
            build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let sites: Vec<UiNodePath> = (graph.nodes().iter())
            .filter_map(|node| node.as_any().downcast_ref::<compiler::ir::DtnCall>())
            .filter_map(|call| call.call_site.clone())
            .collect();
        let pack_site = |pack| UiNodePath::inside(&[NodeId::new(0, pack)], NodeId::new(0, 2));
        assert_eq!(sites, [pack_site(1), pack_site(2)]);
        compile(graph);
    }

    /// Two placements of a pack whose Table spawner a Table scene feeds place that scene twice:
    /// two calls of call sites of their own, each located on its pack UiNode, which compile into
    /// one system.
    #[test]
    fn two_placements_of_a_pack_place_the_scene_it_reads_twice() {
        let rules = rules();
        let (scenes, packs) = with_pack_of(scenes(), &rules, graph_of_words(vec![table_spawner()]));
        let ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let (graph, _) =
            build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
        let sites: Vec<UiNodePath> = (graph.nodes().iter())
            .filter_map(|node| node.as_any().downcast_ref::<compiler::ir::DtnCall>())
            .filter_map(|call| call.call_site.clone())
            .collect();
        let pack_site = |pack| UiNodePath::inside(&[NodeId::new(0, pack)], NodeId::new(0, 1));
        assert_eq!(sites, [pack_site(1), pack_site(2)]);
        compile(graph);
    }

    /// A spawner takes no filter, having no particle to test yet, and the editor clears one its
    /// UiNode holds - authored while its rule spawned nothing: one left is a bug, the spawner
    /// left out with an internal error on its UiNode.
    #[test]
    fn a_spawner_holding_a_filter_is_an_internal_error() {
        let mut ui_graph = graph(vec![UiNodeKind::Rule(RuleCall { entry: SPRAY })]);
        ui_graph.nodes[0].filter.condition = Some("age < 1.0".to_owned());
        let (scenes, rules, packs) = (scenes(), rules(), ParticleScenes::new());
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        assert_eq!(system.rules().count(), 0);
        let [error] = system.errors.as_slice() else {
            panic!("one error: {:?}", system.errors);
        };
        assert_eq!(error.kind(), utils::ErrorKind::Internal);
        assert_eq!(error.find::<NodeId>(), Some(&ui_graph.nodes[0].id));
    }

    /// A pack of rules only, holding no source, reaches every particle of its host, as its rules
    /// placed in the host would.
    #[test]
    fn a_pack_with_no_source_reaches_its_host_s_sources() {
        const PUSH: RuleId = RuleId::from_raw(15);
        let rules = rules_with(PUSH, PUSH_RULE);
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![UiNodeKind::Rule(RuleCall { entry: PUSH })],
        );
        let ui_graph = graph(vec![
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
            UiNodeKind::Scene(SceneCall::new(PACK)),
        ]);
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        let push = (system.rules()).find(|instance| instance.id == packed(2, 1));
        assert!(push.unwrap().filter.lets_every_particle_pass());
    }

    /// A Force rule in a pack holding a spawner pushes the particles of that spawner only.
    #[test]
    fn a_force_rule_in_a_pack_reaches_its_pack_s_source_only() {
        const PUSH: RuleId = RuleId::from_raw(15);
        let rules = rules_with(PUSH, PUSH_RULE);
        let (scenes, packs) = with_pack(
            scenes(),
            &rules,
            vec![
                UiNodeKind::Rule(RuleCall { entry: SPRAY }),
                UiNodeKind::Rule(RuleCall { entry: PUSH }),
            ],
        );
        let ui_graph = graph(vec![
            UiNodeKind::Scene(SceneCall::new(PACK)),
            UiNodeKind::Rule(RuleCall { entry: SPRAY }),
        ]);
        let system = ParticleSystemUiNodes::of(parts(&ui_graph, &scenes, &rules, &packs));
        let push = (system.rules()).find(|instance| instance.id == packed(1, 2));
        assert_eq!(push.unwrap().filter.sources, [packed(1, 1)]);
        let (graph, warnings) =
            build_particle_preview_graph(parts(&ui_graph, &scenes, &rules, &packs)).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        compile(graph);
    }
}
