//! What the document says about its particle scenes' systems: their
//! conflicts, resolved as the most recent change wins, and the hints about
//! what their rules leave to defaults.

use super::{Document, Edit, NodeId, SceneId, input_id};
use compiler::particles::{drive_toggle_id, highest_min_rate};
use slots::prelude::FrequencyValue;
use coollab_formats::ParticleRules;
use coollab_formats::ui_graph::{
    ParticleHint, TurnOff, UiGraph, particle_hints, resolve_particle_conflicts,
};
use slots::prelude::{BoolValue, Value};
use std::collections::BTreeSet;
use utils::{OptionExt, Result};

/// What resolving a document's particle conflicts does: its edits, and what
/// to tell the user of them; `None` when nothing conflicted.
#[derive(Default)]
pub struct ConflictResolution {
    pub edits: Vec<Edit>,
    pub notice: Option<String>,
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
            let Some((ui_graph, rules)) = self.particle_scene_parts(scene)? else {
                continue;
            };
            let dimension = (self.scene(scene).and_then(|scene| scene.dimension()))
                .internal_context("a particle scene has no dimension")?;
            let resolved = resolve_particle_conflicts(
                &ui_graph,
                self.callable_scenes(),
                &rules,
                dimension,
                winners,
            );
            for turn_off in resolved {
                let (edit, said) = match turn_off {
                    TurnOff::Drive { node, role } => (
                        Edit::SetPinValue {
                            id: node,
                            input: input_id(drive_toggle_id(role).as_str()),
                            value: Some(Value::Bool(BoolValue(false))),
                        },
                        format!("Drive {} on '{}'", role.label(), self.label_of(node)),
                    ),
                    TurnOff::Disable(node) => (
                        Edit::SetEnabled {
                            id: node,
                            enabled: false,
                        },
                        format!("'{}'", self.label_of(node)),
                    ),
                };
                edits.push(edit);
                turned_off.push(said);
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

    /// The hints about the particle scene `scene`'s system; none for a scene
    /// of another kind.
    pub fn particle_hints(&self, scene: SceneId) -> Result<Vec<ParticleHint>> {
        let Some((ui_graph, rules)) = self.particle_scene_parts(scene)? else {
            return Ok(Vec::new());
        };
        let dimension = (self.scene(scene).and_then(|scene| scene.dimension()))
            .internal_context("a particle scene has no dimension")?;
        Ok(particle_hints(
            &ui_graph,
            self.callable_scenes(),
            &rules,
            dimension,
        ))
    }

    /// The particle scene `scene`'s graph and the rules it places; `None`
    /// for a scene of another kind.
    fn particle_scene_parts(&self, scene: SceneId) -> Result<Option<(UiGraph, ParticleRules)>> {
        if self.scene(scene).and_then(|scene| scene.dimension()).is_none() {
            return Ok(None);
        }
        let ui_graph = self.to_ui_graph(scene)?;
        let rules = (self.entries())
            .particle_rules(ui_graph.nodes.iter().filter_map(|node| node.kind.rule()));
        Ok(Some((ui_graph, rules)))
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

    fn label_of(&self, node: NodeId) -> String {
        self.node(node).map_or_else(
            || node.to_string(),
            |node| node.payload.instance_label().to_owned(),
        )
    }
}
