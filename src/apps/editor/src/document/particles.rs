//! What the document says about its particle scenes' systems: their
//! conflicts, resolved as the most recent change wins once a change's
//! edits are made, what placing a rule would turn off or override, the
//! columns of the Tables of a population or a Table spawner its rules
//! override, and the hints about what their rules leave to defaults.

use super::{Document, Edit, NodeId, SceneId, input_id};
use compiler::ir::UpdateRate;
use compiler::particles::{Dimension, ReflectedRule, drive_toggle_id};
use coollab_formats::ui_graph::{
    self, ColumnOverride, ParticleHint, TurnOff, UiGraph, overridden_columns, particle_hints,
    particle_rules_min_rate, resolve_particle_conflicts,
};
use coollab_formats::{ParticleRules, RuleCall, RuleId, UiNodeKind};
use slots::prelude::{BoolValue, FrequencyValue, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use utils::Result;

/// What a change's edits may change of the particle scenes' systems: the
/// UiNodes they make win - placed, enabled, a toggle turned on, their rule
/// changed - and the scenes their other edits may put in conflict. Noted
/// as each edit is made ([`Document::note_particle_change`]), and resolved
/// once all of them are ([`Document::particle_conflict_resolution`]), so no
/// way of making a change can skip it.
#[derive(Default)]
pub struct ParticleChanges {
    winners: BTreeSet<NodeId>,
    scenes: BTreeSet<SceneId>,
    /// An edit of what a particle scene may place - a table's columns, a
    /// copy replaced, a scene removed - which reaches its particle scenes
    /// through any number of graphs: every one of them.
    every_scene: bool,
}

/// What resolving a change's particle conflicts does: its edits, and what
/// to tell the user of them; `None` when nothing conflicted.
#[derive(Default)]
pub struct ConflictResolution {
    pub edits: Vec<Edit>,
    pub notice: Option<String>,
}

/// What placing a rule would do, each said as the user is told of it: what
/// the nodes menu tells on hover.
#[derive(Clone, Default)]
pub struct PlacingRule {
    /// What it would turn off, as the notice would say it.
    pub turns_off: Vec<String>,
    /// The columns of the Tables of the population and the Table spawners
    /// it would write over.
    pub overrides: Vec<String>,
}

/// The id of the rule [`Document::placing_rule`] imagines placed: no entry
/// of a project takes it, as no UiNode takes [`imagined_node`].
const IMAGINED_RULE: RuleId = RuleId::from_raw(u64::MAX);

/// The id of a UiNode no document holds: one a check or a menu imagines
/// placed.
pub fn imagined_node() -> NodeId {
    NodeId::new(u64::MAX, u64::MAX)
}

impl Document {
    /// Notes in `changes` what `edit`, about to be made, may change of the
    /// particle scenes' systems. Read before the edit is made: a UiNode it
    /// removes is in no scene after.
    pub fn note_particle_change(&self, edit: &Edit, changes: &mut ParticleChanges) {
        let scene_of = |node: NodeId| self.scene_of(node);
        match edit {
            Edit::AddNode {
                id, scene, kind, ..
            } => match kind {
                // A scene placed may be a pack, which wins as a rule does.
                UiNodeKind::Rule(_) | UiNodeKind::TableOfParticles(_) | UiNodeKind::Scene(_) => {
                    changes.winners.insert(*id);
                    changes.scenes.insert(*scene);
                }
                UiNodeKind::Input(_)
                | UiNodeKind::InheritedInput(_)
                | UiNodeKind::Output(_)
                | UiNodeKind::Value(_) => {
                    changes.scenes.insert(*scene);
                }
            },
            // A filter changed may reach other births: its UiNode wins.
            Edit::SetEnabled { id, enabled: true } | Edit::SetFilter { id, .. } => {
                changes.winners.insert(*id);
            }
            Edit::SetPinValue { id, input, value } => {
                let Some(slot) = (self.node(*id))
                    .and_then(|node| node.payload.scene_input(*input))
                    .filter(|slot| slot.contract.compile_time)
                else {
                    return; // A plain value: compiled into nothing.
                };
                let turned_on = matches!(
                    value.as_ref().or(slot.default.as_ref()),
                    Some(Value::Bool(BoolValue(true)))
                );
                match turned_on {
                    true => {
                        changes.winners.insert(*id);
                    }
                    false => changes.scenes.extend(scene_of(*id)),
                }
            }
            Edit::SetEnabled { id, enabled: false }
            | Edit::RemoveNode(id)
            | Edit::SetKind { id, .. }
            | Edit::SetSplit { id, .. } => changes.scenes.extend(scene_of(*id)),
            Edit::AddWire(wire) | Edit::RemoveWire(wire) | Edit::Rewire(wire) => {
                changes.scenes.extend(scene_of(wire.to.node));
            }
            Edit::SetWireConversion { to, .. } => changes.scenes.extend(scene_of(to.node)),
            // A rule changed is the most recent change: its UiNodes win.
            Edit::UpdateCopy { id, .. } => {
                let rules: Vec<NodeId> = (self.nodes_placing(&[*id]).into_iter())
                    .filter(|node| {
                        (self.node(*node))
                            .is_some_and(|node| matches!(node.payload.kind(), UiNodeKind::Rule(_)))
                    })
                    .collect();
                match rules.is_empty() {
                    true => changes.every_scene = true,
                    false => changes.winners.extend(rules),
                }
            }
            Edit::RemoveScene(_)
            | Edit::MakeTable { .. }
            | Edit::AddColumn { .. }
            | Edit::SetColumn { .. }
            | Edit::RemoveColumn { .. } => changes.every_scene = true,
            // Nothing a system plans from: a position, a name, a cell, what
            // nothing places yet.
            Edit::AddScene { .. }
            | Edit::RenameScene { .. }
            | Edit::AddCopy { .. }
            | Edit::AddAsset { .. }
            | Edit::UpdateAsset { .. }
            | Edit::RemoveAsset(_)
            | Edit::AddTable { .. }
            | Edit::AddRow { .. }
            | Edit::RemoveRow { .. }
            | Edit::SetCell { .. }
            | Edit::RecordSession { .. }
            | Edit::SetMissing { .. }
            | Edit::SetFolder { .. }
            | Edit::SetMetadata { .. }
            | Edit::SetFollowsOrigin { .. }
            | Edit::MoveNode { .. } => {}
        }
    }

    /// What resolves the conflicts `changes` may have made, once their
    /// edits are made, in each particle scene they reach: their winners
    /// win, the others' toggles are turned off or the others disabled
    /// (`coollab_formats::ui_graph::resolve_particle_conflicts`), and the
    /// notice lists each.
    pub fn particle_conflict_resolution(
        &self,
        changes: &ParticleChanges,
    ) -> Result<ConflictResolution> {
        let mut scenes: BTreeSet<SceneId> = (changes.winners.iter())
            .filter_map(|winner| self.scene_of(*winner))
            .chain(changes.scenes.iter().copied())
            .collect();
        if changes.every_scene {
            scenes.extend(self.authored_scenes().map(|(id, _, _)| id));
        }
        let mut edits = Vec::new();
        let mut turned_off = Vec::new();
        for scene in scenes {
            let Some(parts) = self.particle_scene_parts(scene)? else {
                continue;
            };
            for turn_off in parts.resolve(self, &changes.winners) {
                turned_off.push(self.describe(&turn_off));
                edits.push(match turn_off {
                    TurnOff::Drive { node, role } => Edit::SetPinValue {
                        id: node,
                        input: input_id(drive_toggle_id(role).as_str()),
                        value: Some(Value::Bool(BoolValue(false))),
                    },
                    TurnOff::Disable(node) => Edit::SetEnabled {
                        id: node,
                        enabled: false,
                    },
                });
            }
        }
        let notice = (!turned_off.is_empty()).then(|| {
            format!(
                "Turned off what conflicted with the change: {}",
                turned_off.join(", ")
            )
        });
        Ok(ConflictResolution { edits, notice })
    }

    /// What placing `rule` in the particle scene `scene` would turn off,
    /// and which columns of the Tables of its population and its Table
    /// spawners it would write over.
    pub fn placing_rule(&self, scene: SceneId, rule: &Arc<ReflectedRule>) -> Result<PlacingRule> {
        let Some(mut parts) = self.particle_scene_parts(scene)? else {
            return Ok(PlacingRule::default());
        };
        parts.ui_graph.nodes.push(ui_graph::UiNode {
            instance_label: String::new(),
            id: imagined_node(),
            kind: UiNodeKind::Rule(RuleCall {
                entry: IMAGINED_RULE,
            }),
            update_rate: UpdateRate::EveryFrame,
            split_inputs: BTreeSet::new(),
            input_default: None,
            enabled: true,
            compile_time_values: Default::default(),
            filter: Default::default(),
        });
        parts.rules.insert(IMAGINED_RULE, Ok(rule.clone()));
        let turned_off = parts.resolve(self, &BTreeSet::from([imagined_node()]));
        for turn_off in &turned_off {
            ui_graph::turn_off_in(&mut parts.ui_graph, turn_off);
        }
        let overrides = (parts.overridden_columns(self).into_iter())
            .filter(|overridden| overridden.rule == imagined_node())
            .map(|overridden| format!("the Table's `{}` column", overridden.column))
            .collect();
        Ok(PlacingRule {
            turns_off: (turned_off.iter())
                .map(|turn_off| self.describe(turn_off))
                .collect(),
            overrides,
        })
    }

    /// The columns of the Tables of the population and the Table spawners
    /// the rules of the particle scene `scene` write over; none for a scene
    /// of another kind.
    pub fn overridden_columns(&self, scene: SceneId) -> Result<Vec<ColumnOverride<NodeId>>> {
        let Some(parts) = self.particle_scene_parts(scene)? else {
            return Ok(Vec::new());
        };
        Ok(parts.overridden_columns(self))
    }

    /// The hints about the particle scene `scene`'s system; none for a scene
    /// of another kind.
    pub fn particle_hints(&self, scene: SceneId) -> Result<Vec<ParticleHint>> {
        let Some(parts) = self.particle_scene_parts(scene)? else {
            return Ok(Vec::new());
        };
        Ok(particle_hints(
            &parts.ui_graph,
            self.callable_scenes(),
            &parts.rules,
            parts.dimension,
        ))
    }

    /// The highest minimum rate the rules of the particle scene `scene`'s
    /// system ask for, which it steps at least at, whatever its minimum
    /// rate input says; `None` when none asks, or for a scene of another
    /// kind.
    pub fn particle_rules_min_rate(&self, scene: SceneId) -> Result<Option<FrequencyValue>> {
        let Some(parts) = self.particle_scene_parts(scene)? else {
            return Ok(None);
        };
        Ok(particle_rules_min_rate(
            &parts.ui_graph,
            self.callable_scenes(),
            &parts.rules,
            parts.dimension,
        ))
    }

    /// What a filter in the particle scene `scene` may name as its sources,
    /// each with its label: its Tables of particles, its spawner rules and
    /// its packs holding any. None for a scene of another kind.
    pub fn particle_sources(&self, scene: SceneId) -> Result<Vec<(NodeId, String)>> {
        let Some(parts) = self.particle_scene_parts(scene)? else {
            return Ok(Vec::new());
        };
        let sources =
            ui_graph::particle_sources(&parts.ui_graph, self.callable_scenes(), &parts.rules);
        Ok((sources.into_iter())
            .map(|source| (source, self.label_of(source)))
            .collect())
    }

    /// Whether the UiNode `id` takes a filter: a rule spawning nothing, a
    /// pack, or a renderer, of a particle scene.
    pub fn takes_a_filter(&self, id: NodeId) -> bool {
        let in_particle_scene = (self.scene_of(id))
            .and_then(|scene| self.scene(scene))
            .is_some_and(|scene| scene.dimension().is_some());
        let Some(node) = self.node(id).filter(|_| in_particle_scene) else {
            return false;
        };
        let rules = self.entries().particle_rules(node.payload.kind().rule());
        ui_graph::takes_a_filter(node.payload.kind(), self.callable_scenes(), &rules)
    }

    /// The particle scene `scene` as its system is told from; `None` for a
    /// scene of another kind.
    fn particle_scene_parts(&self, scene: SceneId) -> Result<Option<ParticleSceneParts>> {
        let Some(dimension) = self.scene(scene).and_then(|scene| scene.dimension()) else {
            return Ok(None);
        };
        let ui_graph = self.to_ui_graph(scene)?;
        let rules = (self.entries())
            .particle_rules(ui_graph.nodes.iter().filter_map(|node| node.kind.rule()));
        Ok(Some(ParticleSceneParts {
            ui_graph,
            rules,
            dimension,
        }))
    }

    /// The label of `node`, or its id once it is gone.
    pub fn label_of(&self, node: NodeId) -> String {
        self.node(node).map_or_else(
            || node.to_string(),
            |node| node.payload.instance_label().to_owned(),
        )
    }

    /// `turn_off` as the user is told of it.
    fn describe(&self, turn_off: &TurnOff) -> String {
        match turn_off {
            TurnOff::Drive { node, role } => {
                format!("Drive {} on '{}'", role.label(), self.label_of(*node))
            }
            TurnOff::Disable(node) => format!("'{}'", self.label_of(*node)),
        }
    }
}

struct ParticleSceneParts {
    ui_graph: UiGraph,
    rules: ParticleRules,
    dimension: Dimension,
}

impl ParticleSceneParts {
    fn resolve(&self, document: &Document, winners: &BTreeSet<NodeId>) -> Vec<TurnOff> {
        resolve_particle_conflicts(
            &self.ui_graph,
            document.callable_scenes(),
            &self.rules,
            self.dimension,
            winners,
        )
    }

    fn overridden_columns(&self, document: &Document) -> Vec<ColumnOverride<NodeId>> {
        overridden_columns(
            &self.ui_graph,
            document.callable_scenes(),
            &self.rules,
            self.dimension,
        )
    }
}
