//! What the editor tells and does about a particle scene's system before it
//! compiles: its conflicts resolved as the most recent change wins
//! ([`resolve_particle_conflicts`]), and the hints about what its rules leave
//! to defaults ([`particle_hints`]).

use super::particles::{ParticleSceneParts, population_table};
use super::{UiGraph, UiNode, UiNodeIndex};
use crate::UiNodeKind;
use crate::graph_scene::wired_type;
use compiler::particles::{
    AttributeKey, Conflict, Dimension, DtnParticleSystem, Mode, ParticlePopulation,
    ParticleRuleInstance, ReflectedRule, StageKind, Writer, drive_toggle_id,
};
use runtime::NodeId;
use scene_format::CallableScenes;
use slots::prelude::{BoolValue, Value};
use slots::{ElementRole, Table, TypeKind};
use std::collections::{BTreeSet, HashSet};
use strum::IntoEnumIterator;
use utils::{Error, user_error};

/// What turning off resolves of a conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnOff {
    /// The rule UiNode's `drive_<role>` toggle.
    Drive { node: NodeId, role: ElementRole },
    /// The rule or population UiNode, kept with its wiring.
    Disable(NodeId),
}

/// What resolves the conflicts of the particle scene `ui_graph`, in order,
/// the UiNodes of `winners` - those the change being made placed, enabled,
/// turned a toggle on or changed the rule of - winning: the other rules'
/// toggles of an attribute two set are turned off, and the population is
/// disabled beside a spawner or a kill rule, unless it is the winner, which
/// disables them. Between UiNodes none of which wins, the last placed (the
/// highest id) does. A conflict with a population's own column that a winner
/// sets is left, for the compile to report: a column has no toggle.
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
        let Some(turn_off) = (conflicts_of(parts).iter())
            .find_map(|conflict| loser(conflict, winners))
            .filter(|turn_off| !turned_off.contains(turn_off))
        else {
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

/// What a hint is about: what a particle scene's rules leave to defaults
/// that may hide a mistake.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParticleHint {
    /// Some particles are born with no position set: at the origin.
    NothingInitializesPosition,
    /// A pool with a spawner that never ends and no kill rule.
    ParticlesNeverDie,
}

impl ParticleHint {
    /// The user's error it is, carrying it.
    pub fn error(self) -> Error {
        let error = match self {
            ParticleHint::NothingInitializesPosition => user_error!(
                "nothing initializes `position`: every particle starts at the origin"
            )
            .fix("add a rule setting where particles start, unless that is the look you want"),
            ParticleHint::ParticlesNeverDie => {
                user_error!("particles never die: the pool will keep growing")
                    .fix("add a rule killing particles, by their age for instance")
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
    let parts = ParticleSceneParts {
        ui_graph,
        scenes,
        rules,
        dimension,
    };
    let (instances, populations) = system_of(parts);
    let Ok(plan) = DtnParticleSystem::plan_of(dimension, &instances, populations.first()) else {
        return Vec::new();
    };
    let mut hints = Vec::new();
    let position = AttributeKey::Role(ElementRole::Position);
    let unset_at_a_birth = (plan.births.iter()).any(|birth| {
        (birth.compositions.get(&position)).is_none_or(|composition| composition.set.is_none())
    });
    if unset_at_a_birth {
        hints.push(ParticleHint::NothingInitializesPosition);
    }
    let endless_spawner = (instances.iter()).any(|instance| {
        instance.rule.stage(StageKind::EmitCount).is_some()
            && instance.rule.stage(StageKind::Ended).is_none()
    });
    if plan.mode == Mode::Pool && plan.kills.is_empty() && endless_spawner {
        hints.push(ParticleHint::ParticlesNeverDie);
    }
    hints
}

/// The conflicts of `parts`' system, its rules and populations enabled.
fn conflicts_of(parts: ParticleSceneParts) -> Vec<Conflict> {
    let (instances, populations) = system_of(parts);
    DtnParticleSystem::conflicts(parts.dimension, &instances, &populations).unwrap_or_default()
}

/// The enabled rules of `parts` that load, each with its toggles turned off,
/// and its enabled populations, of no column where what is wired into one
/// is no Table.
fn system_of(parts: ParticleSceneParts) -> (Vec<ParticleRuleInstance>, Vec<ParticlePopulation>) {
    let mut instances = Vec::new();
    let mut populations = Vec::new();
    for (index, node) in parts.ui_graph.nodes.iter().enumerate() {
        if !node.enabled {
            continue;
        }
        match &node.kind {
            UiNodeKind::Rule(call) => {
                let Some(Ok(rule)) = parts.rules.get(&call.entry) else {
                    continue;
                };
                if !rule.supports(parts.dimension) {
                    continue;
                }
                instances.push(ParticleRuleInstance {
                    id: node.id,
                    rule: (**rule).clone(),
                    undriven: undriven_roles(rule, node, parts.dimension),
                });
            }
            UiNodeKind::Population(_) => {
                let wired = wired_type(
                    parts.ui_graph,
                    parts.scenes,
                    UiNodeIndex(index),
                    &|_| TypeKind::Color,
                );
                let table = population_table(wired)
                    .or_else(|_| Table::new(Vec::new(), Vec::new()));
                if let Ok(table) = table {
                    populations.push(ParticlePopulation { id: node.id, table });
                }
            }
            UiNodeKind::Scene(_)
            | UiNodeKind::Input(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_) => {}
        }
    }
    (instances, populations)
}

/// The roles whose `drive_<role>` toggle `node`, placing `rule`, has off.
pub(super) fn undriven_roles(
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
        let value = node.compile_time_values.get(&id).or(toggle.default.as_ref());
        matches!(value, Some(Value::Bool(BoolValue(false))))
    };
    ElementRole::iter().filter(|role| is_off(*role)).collect()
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
        Conflict::WithPopulation { population, rule } => {
            Some(match winners.contains(population) && !winners.contains(rule) {
                true => TurnOff::Disable(*rule),
                false => TurnOff::Disable(*population),
            })
        }
        Conflict::TwoSets {
            attribute: AttributeKey::Role(role),
            writers,
            ..
        } => {
            let mut rules = Vec::new();
            let mut population = false;
            for writer in writers {
                match writer {
                    Writer::Population(_) => population = true,
                    Writer::Rule(id, _) => {
                        if !rules.contains(id) {
                            rules.push(*id);
                        }
                    }
                }
            }
            let kept = match population {
                // A column has no toggle: it wins, unless a winner sets it too.
                true if rules.iter().any(|rule| winners.contains(rule)) => return None,
                true => None,
                false => Some(kept(&rules, winners)?),
            };
            (rules.into_iter())
                .find(|rule| Some(*rule) != kept)
                .map(|node| TurnOff::Drive { node, role: *role })
        }
        // One rule instance's own attribute: two of its stages, which its
        // reflection refuses.
        Conflict::TwoSets {
            attribute: AttributeKey::Custom(..),
            ..
        } => None,
    }
}

/// Which of `candidates` wins: the last placed among the winners, or among
/// them all when none is.
fn kept(candidates: &[NodeId], winners: &BTreeSet<NodeId>) -> Option<NodeId> {
    let winning = candidates.iter().filter(|id| winners.contains(id)).max();
    winning.or_else(|| candidates.iter().max()).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ParticleRuleText, ParticleRules, PopulationDeclaration, RuleCall, RuleId};
    use compiler::ir::UpdateRate;
    use scene_format::SceneId;
    use std::sync::Arc;

    const SPRAY: RuleId = RuleId::from_raw(1);
    const CLICK: RuleId = RuleId::from_raw(2);
    const SPHERE: RuleId = RuleId::from_raw(3);
    const KILL: RuleId = RuleId::from_raw(4);
    const PUSH: RuleId = RuleId::from_raw(5);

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

    fn rules() -> ParticleRules {
        [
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
        UiNodeKind::Population(PopulationDeclaration {})
    }

    /// A UiNode of each of `kinds`, the n-th of id n.
    fn graph(kinds: Vec<UiNodeKind>) -> UiGraph {
        UiGraph {
            scene: SceneId::from_raw(10),
            nodes: (kinds.into_iter().zip(1..))
                .map(|(kind, counter)| UiNode {
                    instance_label: format!("node {counter}"),
                    id: id(counter),
                    kind,
                    update_rate: UpdateRate::EveryFrame,
                    split_inputs: BTreeSet::new(),
                    input_default: None,
                    enabled: true,
                    compile_time_values: Default::default(),
                })
                .collect(),
            connections: Vec::new(),
        }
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

    #[test]
    fn the_hints_appear_and_clear() {
        assert_eq!(
            hints(&graph(vec![rule(PUSH)])),
            [
                ParticleHint::NothingInitializesPosition,
                ParticleHint::ParticlesNeverDie
            ]
        );
        assert_eq!(hints(&graph(vec![rule(SPRAY), rule(KILL)])), []);
        let mut toggled = graph(vec![rule(SPRAY), rule(KILL)]);
        turn_off_in(&mut toggled, &drive_off(1, ElementRole::Position));
        assert_eq!(hints(&toggled), [ParticleHint::NothingInitializesPosition]);
    }
}
