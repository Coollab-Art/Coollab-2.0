//! The particle scene: a UiGraph of the graph scene's form, its dimension
//! and its particles' shape (`ParticleShape`). Its Rule UiNodes, each
//! placing a particle rule of the project, its population ("Particles from
//! Table") and its Table spawners ("Spawn from Table") make one particle
//! system; every other UiNode is an
//! ordinary one, read by the rules, or a renderer, drawing the system's
//! particles, its Table input implicit. It has no Output UiNode: it outputs
//! its renderers' images, added - with no renderer placed, the sprite
//! renderer's at its defaults, which no UiNode places - as an Image
//! Generator does, then its particle Table, and for a pool, its deaths Table
//! and the event of its finishing. Every particle scene takes its minimum
//! rate, on top of the highest its rules ask for (`rules_min_rate`). Placed
//! in a scene, it runs a system of its own; packed in another particle scene
//! (`PlacedAs::Pack`), it is inlined into its host's system (`Pack`). See
//! `ui_graph/particles/` for its lowering, and `279-Particle Scene.md`.

use crate::RuleId;
use crate::ui_graph::{
    ColumnOverride, ParticleHint, ParticleSceneParts, ParticleSystemUiNodes, UiGraph,
    build_particle_scene_graph, driven_roles, pack_pins, particle_scene_interface,
    particle_sources,
};
use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::particles::{Dimension, ParticleRule, ParticleShape, ReflectedRule, RuleDeclaration};
use runtime::NodeId;
use scene_format::{InterfaceState, SceneFormat, SceneId, Scenes};
use serde::{Deserialize, Serialize};
use slots::prelude::FrequencyValue;
use slots::{ElementRole, Interface, LibraryEntryId};
use std::collections::BTreeMap;
use std::sync::Arc;
use tasks::TaskContext;
use utils::{Error, Result};

/// The particle rules a project holds - or why one does not load - by the id of their entry: what
/// the Rule UiNodes of its particle scenes place.
pub type ParticleRules = BTreeMap<RuleId, Result<HeldRule>>;

/// A particle rule as its holder keeps it: what it declares, read at once - all its particle
/// scenes' conflicts are found from - and its code reflected, which its holder may reflect later,
/// off the UI thread.
#[derive(Clone, Debug)]
pub struct HeldRule {
    pub declaration: Arc<RuleDeclaration>,
    pub reflection: RuleReflection,
}

/// Where the reflection of a rule's code stands.
#[derive(Clone, Debug)]
pub enum RuleReflection {
    /// Being reflected, on a task: its last reflection meanwhile - none before its first - which
    /// its Rule UiNodes draw their pins from, so they do not flicker while its file is edited. A
    /// particle scene placing it waits for it, its interface pending.
    Pending {
        last: Option<Result<Arc<ParticleRule>>>,
    },
    /// Reflected from what its holder declares, or why its code does not reflect.
    Done(Result<Arc<ParticleRule>>),
}

impl RuleReflection {
    pub fn is_pending(&self) -> bool {
        matches!(self, RuleReflection::Pending { .. })
    }

    /// The latest reflection: its last one while pending; `None` for a rule never reflected yet.
    pub fn latest(&self) -> Option<&Result<Arc<ParticleRule>>> {
        match self {
            RuleReflection::Pending { last } => last.as_ref(),
            RuleReflection::Done(rule) => Some(rule),
        }
    }
}

impl HeldRule {
    /// The pins of a UiNode placing it in a particle scene of `dimension`, from its latest
    /// reflection: pending before its first; failing where its code does not reflect, or not in
    /// `dimension`.
    pub fn interface_in(&self, dimension: Dimension) -> InterfaceState {
        match self.reflection.latest() {
            None => InterfaceState::Pending,
            Some(Err(error)) => InterfaceState::Failed(error.clone()),
            Some(Ok(rule)) => (reflected_in_scene_of(rule, dimension))
                .map(|_| rule.interface().clone())
                .into(),
        }
    }
}

impl From<Arc<ParticleRule>> for HeldRule {
    fn from(rule: Arc<ParticleRule>) -> Self {
        Self {
            declaration: rule.declaration.clone(),
            reflection: RuleReflection::Done(Ok(rule)),
        }
    }
}

/// `rule`'s code in a particle scene of `dimension`, or the error its Rule UiNodes show when it
/// does not compile there.
pub(crate) fn reflected_in_scene_of(
    rule: &ParticleRule,
    dimension: Dimension,
) -> Result<&Arc<ReflectedRule>> {
    rule.reflected_in(dimension).map_err(|error| {
        error
            .context(format!(
                "its rule does not compile in a {} particle scene",
                dimension.label()
            ))
            .fix(format!(
                "make the rule's code compile in {}, or place it in a particle scene of another dimension",
                dimension.label()
            ))
    })
}

/// The particle scenes a particle scene's UiNodes place, each a pack inlined into its system, by
/// the id of their scene. A scene placed there that does not load is none of them, and its
/// UiNode an error.
pub type ParticleScenes = BTreeMap<SceneId, Arc<ParticleScene>>;

/// What a particle scene is besides its graph: the space its particles live in, which it keeps
/// from when it was made, and the shape they have for the physics.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ParticleSceneSettings {
    pub dimension: Dimension,
    pub shape: ParticleShape,
}

/// A particle scene, the scenes its UiNodes run, the rules they place and
/// the particle scenes among those scenes, as they were when it was derived:
/// whoever derives it derives it again when one of those changes. Not a
/// file: it lives in its project's document.
#[derive(Debug, Clone)]
pub struct ParticleScene {
    graph: UiGraph,
    settings: ParticleSceneSettings,
    scenes: Scenes,
    rules: ParticleRules,
    packs: ParticleScenes,
    /// What the default functions of its implicit renderer resolve to
    /// ([`ParticleSceneParts::drawn_by_default`]).
    drawn_by_default: BTreeMap<LibraryEntryId, SceneId>,
    /// Read once: what its graph is built against; pending while a rule it places, directly or
    /// through its packs, or a scene it runs is.
    interface: InterfaceState,
    /// Read once: the pins of a pack placing it in another particle scene.
    pack_pins: Result<Arc<Interface>>,
    /// Read once: [`Self::driven_roles`].
    driven_roles: Vec<ElementRole>,
    /// Read once: whether a pack placing it is a source of its host.
    holds_sources: bool,
    /// Read once: the highest minimum rate its rules ask for.
    rules_min_rate: Option<FrequencyValue>,
    /// Read once: [`Self::hints`].
    hints: Vec<ParticleHint>,
    /// Read once: [`Self::overridden_columns`].
    overridden_columns: Vec<ColumnOverride<NodeId>>,
    /// Read once: [`Self::sources`].
    sources: Vec<NodeId>,
}

impl ParticleScene {
    pub fn new(
        graph: UiGraph,
        settings: ParticleSceneSettings,
        scenes: Scenes,
        rules: ParticleRules,
        packs: ParticleScenes,
    ) -> Self {
        let drawn_by_default = BTreeMap::new();
        let parts = ParticleSceneParts {
            ui_graph: &graph,
            scenes: &scenes,
            rules: &rules,
            packs: &packs,
            settings,
            drawn_by_default: &drawn_by_default,
        };
        let system = ParticleSystemUiNodes::of(parts);
        let is_pending = (rules.values())
            .any(|rule| (rule.as_ref()).is_ok_and(|rule| rule.reflection.is_pending()))
            || (packs.values()).any(|pack| pack.interface.is_pending())
            || scenes.any_pending();
        let interface = if is_pending {
            InterfaceState::Pending
        } else {
            particle_scene_interface(&system).map(Arc::new).into()
        };
        let driven_roles = driven_roles(&system);
        let pack_pins = pack_pins(&system, &driven_roles).map(Arc::new);
        let holds_sources = system.holds_sources();
        let rules_min_rate = system.rules_min_rate();
        let hints = system.hints();
        let overridden_columns = system.overridden_columns();
        let sources = particle_sources(parts);
        Self {
            graph,
            settings,
            scenes,
            rules,
            packs,
            drawn_by_default,
            interface,
            pack_pins,
            driven_roles,
            holds_sources,
            rules_min_rate,
            hints,
            overridden_columns,
            sources,
        }
    }

    /// It, the default functions of its implicit renderer resolving as `drawn_by_default` says
    /// ([`ParticleSceneParts::drawn_by_default`]): its holder's copies of the entries they name.
    pub fn drawing_by_default_with(
        mut self,
        drawn_by_default: BTreeMap<LibraryEntryId, SceneId>,
    ) -> Self {
        self.drawn_by_default = drawn_by_default;
        self
    }

    /// What its graph is built against ([`SceneFormat::interface`]), why it has none, or that a
    /// rule it places is still being reflected.
    pub fn interface_state(&self) -> &InterfaceState {
        &self.interface
    }

    /// The highest minimum rate its rules ask for, which its system steps
    /// at least at whatever its minimum rate input says; `None` when none
    /// asks.
    pub fn rules_min_rate(&self) -> Option<FrequencyValue> {
        self.rules_min_rate.clone()
    }

    /// The pins of a pack placing it in another particle scene: a rule's
    /// (`ui_graph::pack_pins`); why it has none when its Inputs collide with them.
    pub fn pack_pins(&self) -> Result<&Arc<Interface>> {
        self.pack_pins.as_ref().map_err(Error::clone)
    }

    /// The roles its system drives: each its enabled rules drive, its packs' included - a pack
    /// placing it has a `drive_<role>` toggle for each.
    pub fn driven_roles(&self) -> &[ElementRole] {
        &self.driven_roles
    }

    /// Whether its system has a source - a population, a Table spawner or a spawner rule, its
    /// packs' included: what makes a pack placing it a source of its host, which a filter there
    /// may name.
    pub fn holds_sources(&self) -> bool {
        self.holds_sources
    }

    /// The hints about what its rules leave to defaults; none while its system does not plan,
    /// which its compile reports.
    pub fn hints(&self) -> &[ParticleHint] {
        &self.hints
    }

    /// The columns of the Tables of its population and its Table spawners its rules write over
    /// (`ui_graph::overridden_columns`).
    pub fn overridden_columns(&self) -> &[ColumnOverride<NodeId>] {
        &self.overridden_columns
    }

    /// The UiNodes a filter in it may name as its sources, enabled or not: its Tables of
    /// particles, its spawner rules and its packs holding any.
    pub fn sources(&self) -> &[NodeId] {
        &self.sources
    }

    pub(crate) fn parts(&self) -> ParticleSceneParts<'_> {
        ParticleSceneParts {
            ui_graph: &self.graph,
            scenes: &self.scenes,
            rules: &self.rules,
            packs: &self.packs,
            settings: self.settings,
            drawn_by_default: &self.drawn_by_default,
        }
    }
}

impl SceneFormat for ParticleScene {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((
            Interface::clone(self.interface.ready_or_error()?),
            Vec::new(),
        ))
    }

    async fn build_graph(
        &self,
        _: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let interface = self.interface.ready_or_error()?;
        build_particle_scene_graph(self.parts(), interface, bound)
    }
}
