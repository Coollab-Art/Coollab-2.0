use super::interface::particle_table;
use super::role::{ParticleRole, draws_particles};
use super::{ParticleSceneParts, include_renderers_id};
use crate::TableUse;
use crate::graph_scene::wired_type;
use crate::particle_scene::{ParticleScene, RuleReflection, reflected_in_scene_of};
use crate::ui_graph::NodeId;
use crate::ui_graph::{Owner, UiGraph, UiNode, UiNodeIndex, at_node};
use compiler::particles::{
    Conflict, DeclaredInstance, DeclaredSources, HirParticleSystem, ParticleFilter,
    ParticlePopulation, ParticleRule, ParticleRuleInstance, ParticleSources, ParticleTableSpawner,
    ReflectedRule, RuleDeclaration, drive_toggle_id, highest_min_rate, toggle_is_off,
};
use runtime::AuthoredId;
use runtime::UiNodePath;
use scene_format::SceneId;
use slots::prelude::FrequencyValue;
use slots::{ElementRole, InputSlot, Interface, SlotId, Table, ValueType};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::{Error, OptionExt, Result, first_per_key, internal_error, user_error};

/// The one answer to which UiNodes form a particle scene's system, the enabled ones - its own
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
    Rule(RuleMember),
    /// At most one plans: two are a conflict (`Conflict::TwoPopulations`). A Table of no column
    /// when what is wired into one is not a Table (its error is in `errors`).
    Population(ParticlePopulation),
    /// A Table of no column when what is wired into one is not a Table (its error is in
    /// `errors`).
    TableSpawner(ParticleTableSpawner),
    Renderer(Renderer),
}

/// A rule placed in its system: what it declares now - its conflicts are read from it, before
/// its code is reflected - and its code reflected in the system's dimension.
pub(crate) struct RuleMember {
    pub id: UiNodePath,
    pub declaration: Arc<RuleDeclaration>,
    /// Its code reflected in the system's dimension, from `declaration`; `None` while it is pending
    /// - the scene's interface then is too - or where it fails, its error kept.
    pub reflected: Option<(Arc<ParticleRule>, Arc<ReflectedRule>)>,
    pub undriven: HashSet<ElementRole>,
    pub filter: ParticleFilter,
}

impl RuleMember {
    /// It as its declaration says.
    pub fn declared(&self) -> DeclaredInstance<'_> {
        DeclaredInstance {
            id: &self.id,
            declaration: &self.declaration,
            undriven: &self.undriven,
            filter: &self.filter,
        }
    }

    /// Its code reflected in the system's dimension: an internal error before - nothing builds
    /// a scene waiting for its rules - or where it fails, which its scene reports first.
    pub fn reflected(&self) -> Result<&(Arc<ParticleRule>, Arc<ReflectedRule>)> {
        (self.reflected.as_ref())
            .with_internal_context(|| format!("the rule {} is built unreflected", self.id))
    }

    /// Its instance in the system, as [`Self::reflected`].
    fn instance(&self) -> Result<ParticleRuleInstance> {
        let (rule, reflected) = self.reflected()?;
        Ok(ParticleRuleInstance {
            id: self.id.clone(),
            rule: rule.clone(),
            reflected: reflected.clone(),
            undriven: self.undriven.clone(),
            filter: self.filter.clone(),
            // What is wired into it is known once its scene is lowered (`lift_wired_functions`).
            lifted_inputs: HashMap::new(),
        })
    }
}

/// A renderer drawing its system's particles.
pub(crate) struct Renderer {
    pub id: UiNodePath,
    pub filter: ParticleFilter,
    /// Which of its system's drawn Tables it draws (`HirParticleSystem::drawn_output`), when its
    /// filter lets some particles out; `None` while it draws them all.
    pub drawn_table: Option<usize>,
}

/// A particle scene packed in another (`PlacedAs::Pack`), its *host*: a placement of it inlined rather
/// than called, behaving like one rule. Its rules, populations, Table spawners and - while its
/// "include renderers" toggle is on - its renderers join its host's system, their ids enclosed
/// by its `id`'s UiNodes, its own implicit renderer never; each of its toggles turned off turns off
/// that role on every rule of it. Its rules and renderers reach the particles of its own sources
/// only - an Init rule joining their births alone - or with no source of its own, every particle
/// of its host; its filter applies to all of them on top of that, and of their own. The host's
/// mode, capacity, dimension and minimum rate apply.
pub(crate) struct Pack<'a> {
    /// The scene placing it, and its UiNode there.
    pub host: ParticleSceneParts<'a>,
    pub ui_node: UiNodeIndex,
    /// Its UiNode, enclosed by the pack UiNodes leading to its host's scene.
    pub id: UiNodePath,
    pub scene: &'a ParticleScene,
    /// Its pins (`ParticleScene::pack_pins`).
    pub pins: &'a Interface,
    /// What spawns particles in it, its own packs' included: what a filter naming it names.
    pub sources: Vec<UiNodePath>,
}

impl Member<'_> {
    pub fn id(&self) -> &UiNodePath {
        match &self.kind {
            MemberKind::Rule(rule) => &rule.id,
            MemberKind::Population(population) => &population.id,
            MemberKind::TableSpawner(spawner) => &spawner.id,
            MemberKind::Renderer(renderer) => &renderer.id,
        }
    }

    pub fn rule(&self) -> Option<&RuleMember> {
        match &self.kind {
            MemberKind::Rule(rule) => Some(rule),
            MemberKind::Population(_) | MemberKind::TableSpawner(_) | MemberKind::Renderer(_) => {
                None
            }
        }
    }

    fn rule_mut(&mut self) -> Option<&mut RuleMember> {
        match &mut self.kind {
            MemberKind::Rule(rule) => Some(rule),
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
            MemberKind::Rule(rule) => Some(&rule.filter),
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
            MemberKind::Rule(rule) => Some(&mut rule.filter),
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
    fn collect(&mut self, parts: ParticleSceneParts<'a>, hosts: &[SceneId], path: &[AuthoredId]) {
        // Each member's filter, by its index, and each pack's, by its index and that of its
        // first member, as their UiNodes author them.
        let mut authored: Vec<(usize, ParticleFilter<NodeId>)> = Vec::new();
        let mut packs: Vec<(usize, usize, ParticleFilter<NodeId>)> = Vec::new();
        for (index, node) in parts.ui_graph.nodes.iter().enumerate() {
            // Left out, kept with its wiring, whatever it is. The renderer the scene owns draws
            // only when no other does, which the lowering decides.
            if !node.enabled || node.owner == Some(Owner::Scene) {
                continue;
            }
            let index = UiNodeIndex(index);
            let id = UiNodePath::inside(path, node.id().as_authored());
            let role = parts.role_of(&node.kind);
            // The editor clears a filter its UiNode does not take, a rule become a spawner's.
            if !role.may_hold_a_filter() && !node.filter.lets_every_particle_pass() {
                let error = internal_error!("it holds a filter, which it does not take");
                self.errors.push(at_node(node)(error));
                continue;
            }
            let member_role = role.clone().without_scene();
            let kind = match role {
                // A rule whose code fails stays a member: its conflicts are its declaration's,
                // whatever its code.
                ParticleRole::Rule { entry, .. } => match rule_member(parts, node, entry, id) {
                    Ok((rule, reflection_error)) => {
                        self.errors.extend(reflection_error);
                        MemberKind::Rule(rule)
                    }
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
        let wired = wired_type(parts.ui_graph, parts.scenes, index, &|_| ValueType::Color);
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
        path: &[AuthoredId],
        (index, node): (UiNodeIndex, &UiNode),
        scene: &'a ParticleScene,
    ) -> Option<usize> {
        let inner = scene.parts();
        if inner.settings.dimension != parts.settings.dimension {
            let error = user_error!(
                "it places a {} particle scene in a {} one",
                inner.settings.dimension.label(),
                parts.settings.dimension.label()
            )
            .fix(format!(
                "delete it: only a {} particle scene joins this one",
                parts.settings.dimension.label()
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
        let id = UiNodePath::inside(path, node.id().as_authored());
        let pack_path = id.ui_nodes();
        self.packs.push(Pack {
            host: parts,
            ui_node: index,
            id,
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
        for rule in inlined.iter_mut().filter_map(Member::rule_mut) {
            rule.undriven.extend(undriven.iter().copied());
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
    fn narrow_members_from(&mut self, first: usize, path: &[AuthoredId], filter: &ParticleFilter) {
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
        path: &[AuthoredId],
        authored: Vec<(usize, ParticleFilter<NodeId>)>,
        packs: Vec<(usize, usize, ParticleFilter<NodeId>)>,
    ) {
        let read = |packs_of_scene: &[Pack], filter: &ParticleFilter<NodeId>| {
            let sources = (filter.sources.iter())
                .flat_map(|source| {
                    let pack = (packs_of_scene.iter())
                        .find(|pack| pack.id.enclosing() == path && pack.id.own() == source.0);
                    match pack {
                        // A pack of no source keeps its own id, which no particle's source is.
                        Some(pack) if !pack.sources.is_empty() => pack.sources.clone(),
                        Some(_) | None => vec![UiNodePath::inside(path, source.0)],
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
            let Some(pack_path) = self.packs.get(pack).map(|pack| pack.id.ui_nodes()) else {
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
        let Ok(columns) =
            HirParticleSystem::copied_columns(parts.settings.dimension, &self.table_spawners())
        else {
            return;
        };
        let mut errors = Vec::new();
        self.members.retain(|member| {
            let Some(filter) = member.filter() else {
                return true;
            };
            match filter.verify(&columns, parts.settings.dimension) {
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
    pub(super) fn verify(&self) -> Result<()> {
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
        highest_min_rate(
            self.rules()
                .filter_map(|rule| rule.declaration.min_rate.as_ref()),
        )
    }

    /// What makes its system's particles, and steps them: an internal error while one of its rules
    /// is not reflected ([`RuleMember::reflected`]).
    pub fn sources(&self) -> Result<ParticleSources> {
        let mut sources = ParticleSources {
            shape: self.parts.settings.shape,
            ..ParticleSources::default()
        };
        for member in &self.members {
            match &member.kind {
                MemberKind::Rule(rule) => sources.rules.push(rule.instance()?),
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
        Ok(sources)
    }

    /// What makes its system's particles, its rules as they declare themselves: what its
    /// conflicts are found from, before its rules are reflected.
    pub fn declared_sources(&self) -> DeclaredSources<'_> {
        let mut sources = DeclaredSources::default();
        for member in &self.members {
            match &member.kind {
                MemberKind::Rule(rule) => sources.rules.push(rule.declared()),
                MemberKind::Population(population) => sources.populations.push(population.clone()),
                MemberKind::TableSpawner(spawner) => sources.table_spawners.push(spawner.clone()),
                MemberKind::Renderer(_) => {}
            }
        }
        sources
    }

    fn table_spawners(&self) -> Vec<ParticleTableSpawner> {
        (self.members.iter())
            .filter_map(|member| match &member.kind {
                MemberKind::TableSpawner(spawner) => Some(spawner.clone()),
                MemberKind::Rule(_) | MemberKind::Population(_) | MemberKind::Renderer(_) => None,
            })
            .collect()
    }

    pub fn rules(&self) -> impl Iterator<Item = &RuleMember> {
        self.members.iter().filter_map(Member::rule)
    }

    pub fn member(&self, id: &UiNodePath) -> Option<&Member<'a>> {
        self.members.iter().find(|member| member.id() == id)
    }

    /// `error`, which its system located on one of its members (a `UiNodePath` attached), located
    /// on that member's UiNode too, and a pack's on the outermost pack: the UiNode of the scene
    /// compiled placing it.
    pub(super) fn located(&self, error: Error) -> Error {
        let member = (error.find::<UiNodePath>().cloned()).and_then(|id| self.member(&id));
        match member {
            Some(member) => at_member(self.parts.ui_graph, member)(error),
            None => error,
        }
    }

    /// The renderers drawing its particles. With none, the renderer the scene owns draws them
    /// (`Owner::Scene`, placed by its document).
    // TODO(Particles) alpha blending composed in any order, once step 11's forward pass brings
    // order-independent transparency: the images' light is added, which only additive renderers
    // draw, and their alphas combine as coverage (`HirAddedImages`).
    pub(super) fn renderers(&self) -> impl Iterator<Item = (&Member<'a>, &Renderer)> {
        self.members.iter().filter_map(|member| match &member.kind {
            MemberKind::Renderer(renderer) => Some((member, renderer)),
            MemberKind::Rule(_) | MemberKind::Population(_) | MemberKind::TableSpawner(_) => None,
        })
    }

    /// The UiNodes its system reads of the scene inlined by the pack UiNodes `path`: its members
    /// and its packs.
    pub(super) fn ui_nodes_read(&self, path: &[AuthoredId]) -> Vec<UiNodeIndex> {
        (self.members.iter())
            .filter(|member| member.id().enclosing() == path)
            .map(|member| member.index)
            .chain(
                (self.packs.iter())
                    .filter(|pack| pack.id.enclosing() == path)
                    .map(|pack| pack.ui_node),
            )
            .collect()
    }

    /// `conflict`, read at the UiNodes of the scene compiled ([`UiNodePath::outermost`]),
    /// each named once: a pack as one rule. `None` for a conflict within one pack, its own
    /// scene's to resolve.
    pub fn conflict_as_ui_nodes(&self, conflict: &Conflict) -> Option<Conflict<NodeId>> {
        match conflict.map_ids(|path| NodeId::from_authored(path.outermost())) {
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
pub(super) fn at_pack<'n>(compiled: &'n UiGraph, pack: &'n Pack) -> impl Fn(Error) -> Error + 'n {
    at_ui_node_in(compiled, pack.host, pack.ui_node, pack.id.enclosing())
}

/// What adds `member`'s UiNode to an error, and the outermost pack inlining it into the scene
/// `compiled`.
pub(super) fn at_member<'n>(
    compiled: &'n UiGraph,
    member: &'n Member,
) -> impl Fn(Error) -> Error + 'n {
    at_ui_node_in(
        compiled,
        member.parts,
        member.index,
        member.id().enclosing(),
    )
}

/// What adds the UiNode at `index` of `parts` to an error, and the outermost of the pack UiNodes
/// `path`, of the scene `compiled`, inlining `parts`: the one the editor locates it at.
fn at_ui_node_in<'n>(
    compiled: &'n UiGraph,
    parts: ParticleSceneParts<'n>,
    index: UiNodeIndex,
    path: &[AuthoredId],
) -> impl Fn(Error) -> Error + 'n {
    let own = parts.ui_graph.nodes.get(index.0);
    let outermost =
        (path.first()).and_then(|pack| compiled.nodes.iter().find(|node| node.id().0 == *pack));
    move |error| {
        [own, outermost]
            .into_iter()
            .flatten()
            .fold(error, |error, node| at_node(node)(error))
    }
}

/// The rule `entry` that `node` places, its system knowing it by `id`, with its toggles - its
/// code reflected unless pending - and the user error naming the UiNode when its code does not
/// compile in the scene's dimension. A user error naming the UiNode when the rule does not load.
/// Its filter is read apart, once its scene's packs are known (`read_authored_filters`), and
/// verified once the columns its condition may read are (`leave_out_uncompilable_filters`).
fn rule_member(
    parts: ParticleSceneParts,
    node: &UiNode,
    entry: SceneId,
    id: UiNodePath,
) -> Result<(RuleMember, Option<Error>)> {
    let held = match parts.rules.get(&entry) {
        Some(held) => held.as_ref().map_err(Error::clone),
        None => Err(user_error!("its rule is gone").fix("delete the node")),
    }
    .map_err(at_node(node))?;
    // A pending rule's last reflection was made from another declaration: never mixed with this
    // one, it waits for its own.
    let reflected = match &held.reflection {
        RuleReflection::Pending { .. } => Ok(None),
        RuleReflection::Done(reflection) => {
            (reflection.as_ref().map_err(Error::clone)).and_then(|rule| {
                let reflected = reflected_in_scene_of(rule, parts.settings.dimension)?;
                Ok(Some((rule.clone(), reflected.clone())))
            })
        }
    };
    let (reflected, reflection_error) = match reflected {
        Ok(reflected) => (reflected, None),
        Err(error) => (None, Some(at_node(node)(error))),
    };
    let rule = RuleMember {
        id,
        undriven: undriven_roles(held.declaration.drive_toggles(), node),
        declaration: held.declaration.clone(),
        reflected,
        filter: ParticleFilter::default(),
    };
    Ok((rule, reflection_error))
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
        .is_some_and(|toggle| {
            let set = node
                .placement()
                .and_then(|placement| placement.values.get(id));
            toggle_is_off(toggle, set)
        })
}
