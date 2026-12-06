use super::ParticleSceneParts;
use crate::particle_scene::{ParticleRules, ParticleScene, ParticleScenes};
use crate::ui_graph::place::is_wired;
use crate::ui_graph::{UiGraph, UiNodeIndex, upstream_of};
use crate::{PlacedAs, RuleId, TableUse, UiNodeKind};
use runtime::NodeId;
use scene_format::{InterfaceState, Scenes};
use compiler::hir_graph::HirGraph;
use compiler::particles::add_carried_shape_drawing;
use compiler::pin::{OutputPin, TypedAtConstruction};
use slots::{Archetype, ArchetypePart, InputSlot, Interface, SlotId, SlotType, Table};
use utils::{Error, Result, user_error};

/// What a UiNode is to the system of the particle scene it is placed in ([`particle_role`]). A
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
    scenes: &Scenes,
    rules: &ParticleRules,
    packs: &'a ParticleScenes,
) -> ParticleRole<&'a ParticleScene> {
    match kind {
        UiNodeKind::Rule(call) => ParticleRole::Rule {
            entry: call.entry,
            spawns: (rules.get(&call.entry))
                .and_then(|rule| rule.as_ref().ok())
                .is_some_and(|rule| rule.declaration.is_spawner()),
        },
        UiNodeKind::TableOfParticles(declaration) => match declaration.table_use {
            TableUse::Population => ParticleRole::Population,
            TableUse::Spawner => ParticleRole::TableSpawner,
        },
        // A pack as the user placed it, never because of its host
        // (`301-Particle Scene Placements.md`).
        UiNodeKind::Scene(call) => {
            let scene = scenes.get(call.scene);
            let interface = match &scene {
                Ok(scene) => scene.interface().as_ref(),
                Err(error) => InterfaceState::Failed(error),
            };
            match (call.placed_as, packs.get(&call.scene), interface) {
                (PlacedAs::Pack, Some(scene), _) => ParticleRole::Pack(scene),
                // Its scene gone or not loading says so.
                (_, _, InterfaceState::Failed(error)) => ParticleRole::Unloaded(error.clone()),
                // Its host is pending too, and told apart once its scene lands.
                (_, _, InterfaceState::Pending) => ParticleRole::Ordinary,
                (PlacedAs::Pack, None, InterfaceState::Ready(_)) => ParticleRole::Unloaded(
                    user_error!("the scene {} packed here is no particle scene", call.scene)
                        .fix("place it as a scene, from the nodes menu's Images tab"),
                ),
                (PlacedAs::Scene, _, InterfaceState::Ready(interface)) => {
                    match renderer_table_input(interface) {
                        Some(input) => ParticleRole::Renderer {
                            particles: input.contract.id.clone(),
                        },
                        None => ParticleRole::Ordinary,
                    }
                }
            }
        }
        UiNodeKind::Input(_)
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::Value(_) => ParticleRole::Ordinary,
    }
}

/// Whether the renderer UiNode at `index` of a particle scene's `ui_graph`,
/// drawing the Table of its input `particles`, draws the scene's particles:
/// while no wire feeds that input. A wired one is an ordinary UiNode,
/// drawing what is wired. See `281-Renderer Archetype.md`.
pub(super) fn draws_particles(ui_graph: &UiGraph, index: UiNodeIndex, particles: &SlotId) -> bool {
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

/// The shape `particles`, a Table of type `table`, carries, drawn for each input of `interface`
/// drawing the particles' shape (`slots::DefaultFunction::ParticlesShape`) that `is_fed` says
/// nothing else feeds: each such input, and its drawing.
pub fn carried_shape_drawings<'a>(
    graph: &mut HirGraph,
    interface: &'a Interface,
    table: &Table,
    particles: &OutputPin<TypedAtConstruction>,
    is_fed: impl Fn(&SlotId) -> bool,
) -> Result<Vec<(&'a SlotId, OutputPin<TypedAtConstruction>)>> {
    (interface.inputs.iter())
        .filter(|input| input.draws_the_particles_shape() && !is_fed(&input.contract.id))
        .map(|input| {
            let drawing = add_carried_shape_drawing(graph, table, particles.clone())?;
            Ok((&input.contract.id, drawing))
        })
        .collect()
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
