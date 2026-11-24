//! What the editor tells and does about a particle scene's system before it
//! compiles: its conflicts resolved as the most recent change wins
//! ([`resolve_particle_conflicts`]), the columns of the Tables of its
//! population and its Table spawners its rules write over
//! ([`overridden_columns`]), and the hints about what
//! its rules leave to defaults ([`particle_hints`]).

use super::UiGraph;
use super::particles::{ParticleSceneParts, ParticleSystemUiNodes};
use compiler::particles::{
    AttributeKey, Birth, ColumnOverride, Composition, Conflict, Dimension, DtnParticleSystem,
    Field, Mode, ParticleRuleInstance, SpawnSource, StageKind, Writer, drive_toggle_id,
};
use runtime::NodeId;
use scene_format::CallableScenes;
use slots::ElementRole;
use slots::prelude::{BoolValue, Value};
use std::collections::BTreeSet;
use utils::{Error, user_error};

/// What turning off resolves of a conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnOff {
    /// The rule UiNode's `drive_<role>` toggle.
    Drive { node: NodeId, role: ElementRole },
    /// The rule, population or Table spawner UiNode, kept with its wiring.
    Disable(NodeId),
}

/// What resolves the conflicts of the particle scene `ui_graph`, in order,
/// the UiNodes of `winners` - those the change being made placed, enabled,
/// turned a toggle on or changed the rule of - winning: the other rules'
/// toggles of an attribute two set are turned off, and the population is
/// disabled beside a spawner - a rule or a Table spawner - or a kill rule,
/// unless the population wins and the other does not, which disables the
/// other. A pack is one rule, driving the roles its rules drive, and
/// spawning or killing when one of them does. Between UiNodes none of
/// which wins, the one of the highest id does: arbitrary, an id ordering by
/// the session that minted it first, but the same answer every time.
pub fn resolve_particle_conflicts(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    rules: &crate::ParticleRules,
    dimension: Dimension,
    winners: &BTreeSet<NodeId>,
) -> Vec<TurnOff> {
    let mut graph = ui_graph.clone();
    let mut turned_off = Vec::new();
    loop {
        let parts = ParticleSceneParts {
            ui_graph: &graph,
            scenes,
            rules,
            dimension,
        };
        let Some(turn_off) = (conflicts_of(parts).iter()).find_map(|conflict| {
            loser(conflict, winners).filter(|turn_off| !turned_off.contains(turn_off))
        }) else {
            return turned_off;
        };
        turn_off_in(&mut graph, &turn_off);
        turned_off.push(turn_off);
    }
}

/// `turn_off` made in `graph`.
pub fn turn_off_in(graph: &mut UiGraph, turn_off: &TurnOff) {
    let id = match turn_off {
        TurnOff::Drive { node, .. } | TurnOff::Disable(node) => *node,
    };
    let Some(node) = graph.nodes.iter_mut().find(|node| node.id == id) else {
        return;
    };
    match turn_off {
        TurnOff::Drive { role, .. } => {
            node.compile_time_values
                .insert(drive_toggle_id(*role), Value::Bool(BoolValue(false)));
        }
        TurnOff::Disable(_) => node.enabled = false,
    }
}

/// The columns of the Tables of the population and the Table spawners of the
/// particle scene `ui_graph` its rules write over at birth: each column is
/// its attribute's starting value, which the rule's Set replaces. Never
/// silent: the UiNode the Table is wired into and the nodes menu say it.
/// None while its system does not plan, which its compile reports. A pack's
/// Table, or its rule, is the pack's; one within a pack its scene says.
pub fn overridden_columns(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    rules: &crate::ParticleRules,
    dimension: Dimension,
) -> Vec<ColumnOverride> {
    let system_nodes = ParticleSystemUiNodes::of(ParticleSceneParts {
        ui_graph,
        scenes,
        rules,
        dimension,
    });
    let owner = |id: NodeId| system_nodes.owner_of(id).unwrap_or(id);
    (DtnParticleSystem::overridden_columns(dimension, &system_nodes.sources()).unwrap_or_default())
        .into_iter()
        .map(|overridden| ColumnOverride {
            ui_node: owner(overridden.ui_node),
            rule: owner(overridden.rule),
            column: overridden.column,
        })
        .filter(|overridden| overridden.ui_node != overridden.rule)
        .collect()
}

/// What a hint is about: what a particle scene's rules leave to defaults
/// that may hide a mistake.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParticleHint {
    /// Some particles are born with no position set: at the origin.
    NothingInitializesPosition,
    /// A pool with no kill rule and a spawner that never ends - a Table spawner never does -
    /// whose particles live forever (Never Die).
    ParticlesNeverDie,
}

impl ParticleHint {
    /// The user's error it is, carrying it.
    pub fn error(self) -> Error {
        let error = match self {
            // TODO(Particles) below a warning: a hint, which the user may well want as it is,
            // once the errors have a severity under a warning's.
            ParticleHint::NothingInitializesPosition => user_error!(
                "nothing initializes `position`: every particle starts at the origin"
            )
            .fix("add a rule setting where particles start, unless that is the look you want"),
            // TODO(Particles) a warning, not an error: the scene runs, only ever more slowly.
            ParticleHint::ParticlesNeverDie => {
                user_error!("particles never die: the pool will keep growing")
                    .fix("give them a lifetime instead of Never Die, or add a rule killing them")
            }
        };
        error.attach(self)
    }
}

/// The hints about the particle scene `ui_graph`'s system as it plans; none
/// while it does not plan, which its compile reports.
pub fn particle_hints(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    rules: &crate::ParticleRules,
    dimension: Dimension,
) -> Vec<ParticleHint> {
    let system_nodes = ParticleSystemUiNodes::of(ParticleSceneParts {
        ui_graph,
        scenes,
        rules,
        dimension,
    });
    let sources = system_nodes.sources();
    let Ok(plan) = DtnParticleSystem::plan_of(dimension, &sources) else {
        return Vec::new();
    };
    let instances = sources.rules;
    let mut hints = Vec::new();
    let position = AttributeKey::Role(ElementRole::Position);
    let unset_at_a_birth = (plan.births.iter()).any(|birth| {
        (birth.compositions.get(&position)).is_none_or(|composition| composition.set.is_none())
    });
    if unset_at_a_birth {
        hints.push(ParticleHint::NothingInitializesPosition);
    }
    let immortal_births_without_end = (plan.births.iter()).any(|birth| {
        let endless = match birth.source {
            SpawnSource::SpawnerRule(spawner) => (instances.iter())
                .find(|instance| instance.id == spawner)
                .is_some_and(|instance| instance.rule.stage(StageKind::Ended).is_none()),
            SpawnSource::TableSpawner(_) => true,
            SpawnSource::Population(_) => false,
        };
        endless && lives_forever(birth, &instances)
    });
    if plan.mode == Mode::Pool && plan.kills.is_empty() && immortal_births_without_end {
        hints.push(ParticleHint::ParticlesNeverDie);
    }
    hints
}

/// Whether `birth`'s particles live forever: their lifetime set, with nothing multiplying or
/// adding to it, to a number known at compile time no age reaches (Never Die's). A lifetime an
/// input gives is not known: it may be anything.
fn lives_forever(birth: &Birth, instances: &[ParticleRuleInstance]) -> bool {
    let lifetime = AttributeKey::Role(ElementRole::Lifetime);
    let Some(Composition {
        set: Some(Writer::Rule(id, kind)),
        multiply,
        add,
    }) = birth.compositions.get(&lifetime)
    else {
        return false;
    };
    let constant = (instances.iter())
        .find(|instance| instance.id == *id)
        .and_then(|instance| instance.rule.stage(*kind))
        .and_then(|stage| {
            (stage.constant_writes.iter())
                .find(|(field, _)| *field == Field::Role(ElementRole::Lifetime))
                .map(|(_, number)| *number)
        });
    multiply.is_empty()
        && add.is_empty()
        && constant.is_some_and(|number| number >= f64::from(f32::MAX))
}

/// The conflicts of `parts`' system between its UiNodes, a pack's rules
/// read as the pack: one within a pack is its own scene's to resolve.
fn conflicts_of(parts: ParticleSceneParts) -> Vec<Conflict> {
    let system_nodes = ParticleSystemUiNodes::of(parts);
    (DtnParticleSystem::conflicts(parts.dimension, &system_nodes.sources()).unwrap_or_default())
        .iter()
        .filter_map(|conflict| system_nodes.between_ui_nodes(conflict))
        .collect()
}

/// What turning off resolves `conflict`, `winners` winning; `None` when
/// nothing can.
fn loser(conflict: &Conflict, winners: &BTreeSet<NodeId>) -> Option<TurnOff> {
    match conflict {
        Conflict::TwoPopulations(populations) => {
            let kept = kept(populations, winners)?;
            (populations.iter())
                .find(|population| **population != kept)
                .map(|population| TurnOff::Disable(*population))
        }
        Conflict::WithPopulation {
            population,
            ui_node,
        } => Some(
            match winners.contains(population) && !winners.contains(ui_node) {
                true => TurnOff::Disable(*ui_node),
                false => TurnOff::Disable(*population),
            },
        ),
        Conflict::TwoSets {
            attribute: AttributeKey::Role(role),
            writers,
            ..
        } => {
            // Rules only: a population's column is a starting value, no Set.
            let mut rules = Vec::new();
            for writer in writers {
                if let Writer::Rule(id, _) = writer
                    && !rules.contains(id)
                {
                    rules.push(*id);
                }
            }
            let kept = kept(&rules, winners)?;
            (rules.into_iter())
                .find(|rule| *rule != kept)
                .map(|node| TurnOff::Drive { node, role: *role })
        }
        // One rule instance's own attribute: two of its stages, which its
        // reflection refuses. A Table's column and the source: no rule writes them.
        Conflict::TwoSets {
            attribute: AttributeKey::Custom(..) | AttributeKey::Column(_) | AttributeKey::Source,
            ..
        } => None,
    }
}

/// Which of `candidates` wins: the highest id among the winners, or among
/// them all when none is.
fn kept(candidates: &[NodeId], winners: &BTreeSet<NodeId>) -> Option<NodeId> {
    let winning = candidates.iter().filter(|id| winners.contains(id)).max();
    winning.or_else(|| candidates.iter().max()).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ParticleRuleText, ParticleRules, RuleCall, RuleId, TableUse, UiNodeKind};
    use scene_format::SceneId;
    use std::sync::Arc;

    const SPRAY: RuleId = RuleId::from_raw(1);
    const CLICK: RuleId = RuleId::from_raw(2);
    const SPHERE: RuleId = RuleId::from_raw(3);
    const KILL: RuleId = RuleId::from_raw(4);
    const PUSH: RuleId = RuleId::from_raw(5);
    const NEVER_DIE: RuleId = RuleId::from_raw(6);

    /// A spawner setting the position and velocity of its births.
    const SPRAY_RULE: &str = r#"
```wgsl
struct SpawnOut { position: Vec, velocity: Vec }
fn emit_count() -> u32 { return 2u; }
fn spawn() -> SpawnOut { return SpawnOut(Vec(), Vec()); }
```
"#;

    /// A spawner setting the position of its births.
    const CLICK_RULE: &str = r#"
```wgsl
struct SpawnOut { position: Vec }
fn emit_count() -> u32 { return 1u; }
fn spawn() -> SpawnOut { return SpawnOut(Vec()); }
```
"#;

    /// Sets the position of every newborn.
    const SPHERE_RULE: &str = r#"
```wgsl
struct InitOut { position: Vec }
fn init() -> InitOut { return InitOut(Vec()); }
```
"#;

    const KILL_RULE: &str = r#"
```wgsl
struct KillIn { age: f32 }
fn kill(p: KillIn) -> bool { return p.age > 1.0; }
```
"#;

    /// A spawner setting only the velocity of its births.
    const PUSH_RULE: &str = r#"
```wgsl
struct SpawnOut { velocity: Vec }
fn emit_count() -> u32 { return 1u; }
fn spawn() -> SpawnOut { return SpawnOut(Vec()); }
```
"#;

    /// Its newborns live forever.
    const NEVER_DIE_RULE: &str = r#"
```wgsl
struct InitOut { lifetime: f32 }
fn init() -> InitOut { return InitOut(3.4028235e38); }
```
"#;

    fn rules() -> ParticleRules {
        [
            (NEVER_DIE, NEVER_DIE_RULE),
            (SPRAY, SPRAY_RULE),
            (CLICK, CLICK_RULE),
            (SPHERE, SPHERE_RULE),
            (KILL, KILL_RULE),
            (PUSH, PUSH_RULE),
        ]
        .into_iter()
        .map(|(id, text)| {
            let text = ParticleRuleText {
                text: format!("```json5\n{{}}\n```\n{text}"),
            };
            (id, Ok(Arc::new(text.reflect().unwrap())))
        })
        .collect()
    }

    fn rule(entry: RuleId) -> UiNodeKind {
        UiNodeKind::Rule(RuleCall { entry })
    }

    fn population() -> UiNodeKind {
        TableUse::Population.kind()
    }

    /// A UiNode of each of `kinds`, the n-th of id n.
    fn graph(kinds: Vec<UiNodeKind>) -> UiGraph {
        UiGraph::of_kinds(SceneId::from_raw(10), kinds)
    }

    fn id(counter: u64) -> NodeId {
        NodeId::new(0, counter)
    }

    fn resolve(ui_graph: &UiGraph, winners: &[u64]) -> Vec<TurnOff> {
        let winners = winners.iter().map(|counter| id(*counter)).collect();
        resolve_particle_conflicts(
            ui_graph,
            &CallableScenes::new(),
            &rules(),
            Dimension::Two,
            &winners,
        )
    }

    fn hints(ui_graph: &UiGraph) -> Vec<ParticleHint> {
        particle_hints(ui_graph, &CallableScenes::new(), &rules(), Dimension::Two)
    }

    fn drive_off(node: u64, role: ElementRole) -> TurnOff {
        TurnOff::Drive {
            node: id(node),
            role,
        }
    }

    /// Two spawners each set where their own births start: no conflict.
    #[test]
    fn two_spawners_setting_their_own_births_do_not_conflict() {
        assert_eq!(resolve(&graph(vec![rule(SPRAY), rule(CLICK)]), &[2]), []);
    }

    /// An Init rule reaching both spawners' births, placed last, wins over
    /// each of them.
    #[test]
    fn an_init_rule_placed_after_two_spawners_turns_both_off() {
        let ui_graph = graph(vec![rule(SPRAY), rule(CLICK), rule(SPHERE)]);
        let turned_off = resolve(&ui_graph, &[3]);
        assert_eq!(turned_off.len(), 2, "{turned_off:?}");
        assert!(turned_off.contains(&drive_off(1, ElementRole::Position)));
        assert!(turned_off.contains(&drive_off(2, ElementRole::Position)));
    }

    /// A toggle turned on wins over the rule that won before: the most
    /// recent change wins.
    #[test]
    fn a_toggle_turned_on_wins_over_the_init_rule() {
        let mut ui_graph = graph(vec![rule(SPRAY), rule(SPHERE)]);
        turn_off_in(&mut ui_graph, &drive_off(1, ElementRole::Position));
        assert_eq!(resolve(&ui_graph, &[2]), []);
        ui_graph.nodes[0].compile_time_values.clear();
        assert_eq!(
            resolve(&ui_graph, &[1]),
            [drive_off(2, ElementRole::Position)]
        );
    }

    /// The population is exclusive with spawners and kill rules: which is
    /// disabled depends on which was the change.
    #[test]
    fn a_population_and_a_spawner_resolve_on_enabled() {
        let ui_graph = graph(vec![population(), rule(SPRAY), rule(KILL)]);
        assert_eq!(
            resolve(&ui_graph, &[2]),
            [TurnOff::Disable(id(1))],
            "placing a spawner disables the population"
        );
        let turned_off = resolve(&ui_graph, &[1]);
        assert_eq!(turned_off.len(), 2, "{turned_off:?}");
        assert!(turned_off.contains(&TurnOff::Disable(id(2))));
        assert!(turned_off.contains(&TurnOff::Disable(id(3))));
    }

    /// A disabled rule is in no conflict.
    #[test]
    fn a_disabled_rule_does_not_conflict() {
        let mut ui_graph = graph(vec![population(), rule(SPRAY)]);
        ui_graph.nodes[1].enabled = false;
        assert_eq!(resolve(&ui_graph, &[1]), []);
    }

    /// A toggle turned off, and a UiNode disabled, change what compiles.
    #[test]
    fn toggles_and_enabled_are_in_the_compile_hash() {
        let ui_graph = graph(vec![rule(SPRAY)]);
        let mut toggled = ui_graph.clone();
        turn_off_in(&mut toggled, &drive_off(1, ElementRole::Velocity));
        assert_ne!(ui_graph.compile_hash(), toggled.compile_hash());
        let mut disabled = ui_graph.clone();
        disabled.nodes[0].enabled = false;
        assert_ne!(ui_graph.compile_hash(), disabled.compile_hash());
    }

    /// A pack is one rule: an Init rule placed beside one whose spawner sets the position turns
    /// the pack's toggle off, and a pack enabled beside the population disables it. Its own
    /// rules never conflict with each other here: that is its scene's to resolve.
    #[test]
    fn a_pack_resolves_as_one_rule() {
        let pack_scene = SceneId::from_raw(20);
        let pack = crate::ParticleScene::new(
            UiGraph::of_kinds(pack_scene, vec![rule(SPRAY), rule(CLICK)]),
            Dimension::Two,
            CallableScenes::new(),
            rules(),
        );
        let mut scenes = CallableScenes::new();
        scenes.insert_keeping_compiles(scene_format::CallableScene::from_source(
            pack_scene,
            "pack",
            scene_format::SceneHashes::of_whole_source(20),
            pack,
        ));
        let resolve = |ui_graph: &UiGraph, winners: &[u64]| {
            let winners = winners.iter().map(|counter| id(*counter)).collect();
            resolve_particle_conflicts(ui_graph, &scenes, &rules(), Dimension::Two, &winners)
        };
        let packed = || UiNodeKind::Scene(crate::SceneCall::new(pack_scene));
        assert_eq!(resolve(&graph(vec![packed()]), &[1]), []);
        assert_eq!(
            resolve(&graph(vec![packed(), rule(SPHERE)]), &[2]),
            [drive_off(1, ElementRole::Position)]
        );
        assert_eq!(
            resolve(&graph(vec![population(), packed()]), &[2]),
            [TurnOff::Disable(id(1))]
        );
    }

    /// A spawner's particles die of age, unless Never Die makes them live forever, and no kill
    /// rule kills them: then the pool keeps growing, which a hint says.
    #[test]
    fn the_hints_appear_and_clear() {
        assert_eq!(
            hints(&graph(vec![rule(PUSH)])),
            [ParticleHint::NothingInitializesPosition]
        );
        assert_eq!(
            hints(&graph(vec![rule(PUSH), rule(NEVER_DIE)])),
            [
                ParticleHint::NothingInitializesPosition,
                ParticleHint::ParticlesNeverDie
            ]
        );
        assert_eq!(
            hints(&graph(vec![rule(SPRAY), rule(NEVER_DIE), rule(KILL)])),
            []
        );
        assert_eq!(hints(&graph(vec![rule(SPRAY), rule(KILL)])), []);
        let mut toggled = graph(vec![rule(SPRAY), rule(KILL)]);
        turn_off_in(&mut toggled, &drive_off(1, ElementRole::Position));
        assert_eq!(hints(&toggled), [ParticleHint::NothingInitializesPosition]);
    }
}
