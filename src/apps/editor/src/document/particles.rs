//! What the document says about its particle scenes' systems: their
//! conflicts, resolved as the most recent change wins, what placing a rule
//! would turn off, and the hints about what their rules leave to defaults.

use super::{Document, Edit, NodeId, SceneId, input_id};
use compiler::ir::UpdateRate;
use compiler::particles::{Dimension, ReflectedRule, drive_toggle_id, highest_min_rate};
use coollab_formats::ui_graph::{
    self, ParticleHint, TurnOff, UiGraph, particle_hints, resolve_particle_conflicts,
};
use coollab_formats::{ParticleRules, RuleCall, RuleId, UiNodeKind};
use slots::prelude::{BoolValue, FrequencyValue, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use utils::Result;

/// What resolving a document's particle conflicts does: its edits, and what
/// to tell the user of them; `None` when nothing conflicted.
#[derive(Default)]
pub struct ConflictResolution {
    pub edits: Vec<Edit>,
    pub notice: Option<String>,
}

/// The id of the rule [`Document::placing_rule_turns_off`] imagines placed:
/// no entry of a project takes it, as no UiNode takes [`imagined_node`].
const IMAGINED_RULE: RuleId = RuleId::from_raw(u64::MAX);

fn imagined_node() -> NodeId {
    NodeId::new(u64::MAX, u64::MAX)
}

impl Document {
    /// What resolves the conflicts of the particle scenes holding UiNodes of
    /// `winners` - those the change being made placed, enabled, turned a
    /// toggle on or changed the rule of - which win: the edits turning the
    /// others' toggles off or disabling them
    /// (`coollab_formats::ui_graph::resolve_particle_conflicts`), and the
    /// notice listing each.
    pub fn particle_conflict_resolution(
        &self,
        winners: &BTreeSet<NodeId>,
    ) -> Result<ConflictResolution> {
        let scenes: BTreeSet<SceneId> = (winners.iter())
            .filter_map(|winner| self.scene_of(*winner))
            .collect();
        let mut edits = Vec::new();
        let mut turned_off = Vec::new();
        for scene in scenes {
            let Some(parts) = self.particle_scene_parts(scene)? else {
                continue;
            };
            for turn_off in parts.resolve(self, winners) {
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
    /// each said as the notice would: what the nodes menu tells on hover.
    pub fn placing_rule_turns_off(
        &self,
        scene: SceneId,
        rule: &Arc<ReflectedRule>,
    ) -> Result<Vec<String>> {
        let Some(mut parts) = self.particle_scene_parts(scene)? else {
            return Ok(Vec::new());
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
        });
        parts.rules.insert(IMAGINED_RULE, Ok(rule.clone()));
        let turned_off = parts.resolve(self, &BTreeSet::from([imagined_node()]));
        Ok(turned_off
            .iter()
            .map(|turn_off| self.describe(turn_off))
            .collect())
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

    /// The highest minimum rate the enabled rules of the particle scene
    /// `scene` ask for, which it steps at least at, whatever its minimum
    /// rate input says; `None` when none asks.
    pub fn particle_rules_min_rate(&self, scene: SceneId) -> Option<FrequencyValue> {
        let graph = self.scene(scene)?.graph_source()?.graph();
        let rules = (graph.nodes())
            .filter(|(_, node)| node.payload.enabled())
            .filter_map(|(_, node)| {
                let rule = self.entries().rules.get(&node.payload.kind().rule()?)?;
                rule.reflected.as_deref().ok()
            });
        highest_min_rate(rules)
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

    /// `turn_off` as the user is told of it.
    fn describe(&self, turn_off: &TurnOff) -> String {
        let label_of = |node: NodeId| {
            self.node(node).map_or_else(
                || node.to_string(),
                |node| node.payload.instance_label().to_owned(),
            )
        };
        match turn_off {
            TurnOff::Drive { node, role } => {
                format!("Drive {} on '{}'", role.label(), label_of(*node))
            }
            TurnOff::Disable(node) => format!("'{}'", label_of(*node)),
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
}
