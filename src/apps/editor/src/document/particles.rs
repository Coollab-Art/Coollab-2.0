//! What the document says about its particle scenes' systems: their
//! conflicts, resolved as the most recent change wins once a change's
//! edits are made, the filters its UiNodes do not take, cleared then too,
//! what placing a rule would turn off or override, the columns of the
//! Tables of a population or a Table spawner its rules override, and the
//! hints about what their rules leave to defaults.

use super::{Document, Edit, EntryInProject, HolderId, NodeId, Origin, SceneId, input_id};
use compiler::particles::{ParticleFilter, RuleDeclaration, drive_toggle_id};
use coollab_formats::ui_graph::{
    self, ColumnOverride, ParticleHint, ParticleRole, ParticleSceneParts, TurnOff, UiGraph,
    overridden_columns, resolve_particle_conflicts,
};
use coollab_formats::{
    HeldRule, ParticleRules, ParticleSceneSettings, RuleReflection, StoredKind,
    default_particle_renderer,
};
use slots::Dimension;
use slots::prelude::{BoolValue, FrequencyValue, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use utils::Result;

/// What a change's edits may change of the particle scenes' systems: the
/// UiNodes they make win - placed, enabled, a toggle turned on, their rule
/// changed - and the scenes their other edits may put in conflict. Noted
/// as each edit is made ([`Document::note_particle_change`]), and resolved
/// once all of them are ([`Document::settle_particle_changes`]), so no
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

/// What resolving a change's particle conflicts, or clearing the filters
/// its UiNodes do not take, does: its edits, and what to tell the user of
/// them; `None` when there was nothing to do.
#[derive(Default)]
pub struct ParticleEdits {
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
const IMAGINED_RULE: SceneId = SceneId::from_raw(u64::MAX);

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
            } => {
                let in_particle_scene =
                    (self.scene(*scene)).is_some_and(EntryInProject::is_particle_scene);
                if in_particle_scene && self.entries().particle_role(kind).is_system_part() {
                    changes.winners.insert(*id);
                }
                changes.scenes.insert(*scene);
            }
            Edit::AddOwned { owner, .. } => changes.scenes.extend(self.scene_of(*owner)),
            Edit::AddHeld { scene, .. } => {
                changes.scenes.insert(*scene);
            }
            // A filter changed may reach other births: its UiNode wins.
            Edit::SetEnabled { id, enabled: true } | Edit::SetFilter { id, .. } => {
                changes.winners.insert(*id);
            }
            Edit::SetSlotValue { id, input, value } => {
                // A layer's value is none a particle scene reads.
                let HolderId::Node(id) = id else {
                    return;
                };
                let Some(slot) = (self.node(*id))
                    .and_then(|node| node.payload.derived().scene_input(*input))
                    .filter(|slot| slot.contract.compile_time)
                else {
                    return; // A plain value: compiled into nothing.
                };
                let turned_on = matches!(
                    // A toggle is the same in both dimensions.
                    value
                        .as_ref()
                        .or(slot.fields(Dimension::Two).default.as_ref()),
                    Some(Value::Bool(BoolValue(true)))
                );
                if turned_on {
                    changes.winners.insert(*id);
                } else {
                    changes.scenes.extend(scene_of(*id))
                }
            }
            Edit::SetEnabled { id, enabled: false }
            | Edit::RemoveNode(id)
            | Edit::SetKind { id, .. }
            | Edit::SetOwnedOutput { id, .. }
            | Edit::SetSplit { id, .. } => changes.scenes.extend(scene_of(*id)),
            Edit::AddWire { wire, .. } | Edit::RemoveWire(wire) | Edit::Rewire(wire) => {
                changes.scenes.extend(scene_of(wire.to.node));
            }
            Edit::SetWireConversion { to, .. } => changes.scenes.extend(scene_of(to.node)),
            Edit::UpdateCopy { id, .. } => self.note_rule_changed(*id, changes),
            Edit::RemoveScene(_)
            | Edit::MakeTable { .. }
            | Edit::AddColumn { .. }
            | Edit::SetColumn { .. }
            | Edit::RemoveColumn { .. } => changes.every_scene = true,
            // Nothing a system's conflicts come from: a position, a name, a cell, the particles'
            // shape, what nothing places yet, how a UiNode or a scene trades its image for speed.
            Edit::AddScene { .. }
            | Edit::SetResolutionScale { .. }
            | Edit::SetBake { .. }
            | Edit::SetSceneResolutionScale { .. }
            | Edit::RenameScene { .. }
            | Edit::AddCopy { .. }
            | Edit::AddAsset { .. }
            | Edit::UpdateAsset { .. }
            | Edit::RemoveAsset(_)
            | Edit::AddTable { .. }
            | Edit::AddNodeTable { .. }
            | Edit::AddControllerMapping { .. }
            | Edit::SetControllerMapping { .. }
            | Edit::RemoveControllerMapping(_)
            | Edit::SetControlReading { .. }
            | Edit::SetPlaybackSpeed(_)
            | Edit::SetAudioSource(_)
            // A Switcher holds no particle system: its clips place particle scenes whole.
            | Edit::AddClip { .. }
            | Edit::MoveClip { .. }
            | Edit::SetClipWhileHidden { .. }
            | Edit::AddLayer { .. }
            | Edit::RemoveLayer(_)
            | Edit::SetLayerOrder { .. }
            | Edit::RenameLayer { .. }
            | Edit::AddGridColumn { .. }
            | Edit::RemoveGridColumn { .. }
            | Edit::SetGridColumnOrder { .. }
            | Edit::RenameGridColumn { .. }
            | Edit::SetDefaultWhileHidden { .. }
            | Edit::AddRow { .. }
            | Edit::RemoveRow { .. }
            | Edit::SetCell { .. }
            | Edit::RecordSession { .. }
            | Edit::SetMissing { .. }
            | Edit::SetFolder { .. }
            | Edit::SetMetadata { .. }
            | Edit::SetDependencies { .. }
            | Edit::SetParticleShape { .. }
            | Edit::SetValuesSetByOwner { .. }
            | Edit::MoveNode { .. } => {}
        }
    }

    /// Notes in `changes` the copy `entry` changed - updated, or its rule reflected anew - which
    /// is the most recent change: the Rule UiNodes placing it win; without any, every particle
    /// scene may conflict anew.
    pub(super) fn note_rule_changed(&self, entry: SceneId, changes: &mut ParticleChanges) {
        let rules: Vec<NodeId> = (self.nodes_placing(&[entry]).into_iter())
            .filter(|node| {
                (self.node(*node)).is_some_and(|node| node.payload.node.kind().rule().is_some())
            })
            .collect();
        if rules.is_empty() {
            changes.every_scene = true
        } else {
            changes.winners.extend(rules)
        }
    }

    /// Settles what `changes`' edits, all made, leave the particle scenes,
    /// `apply` making each step's edits: the filters UiNodes hold and do not
    /// take cleared first - the systems the conflicts are read from refuse
    /// them - then the conflicts resolved. The notices to show.
    pub fn settle_particle_changes(
        &mut self,
        changes: &ParticleChanges,
        mut apply: impl FnMut(&mut Self, Vec<Edit>) -> Result<()>,
    ) -> Result<Vec<String>> {
        let cleared = self.edits_clearing_untaken_filters();
        apply(self, cleared.edits)?;
        let resolution = self.particle_conflict_resolution(changes)?;
        apply(self, resolution.edits)?;
        Ok(cleared
            .notice
            .into_iter()
            .chain(resolution.notice)
            .collect())
    }

    /// What clears the filter of each UiNode holding one it does not take
    /// (`UiNode::holds_a_filter_it_does_not_take`), and the notice listing
    /// each: such a filter must not exist, the lowering refusing it.
    pub fn edits_clearing_untaken_filters(&self) -> ParticleEdits {
        let mut edits = Vec::new();
        let mut cleared = Vec::new();
        for (id, node) in self.nodes() {
            if !node.payload.holds_a_filter_it_does_not_take() {
                continue;
            }
            edits.push(Edit::SetFilter {
                id,
                filter: ParticleFilter::default(),
            });
            let label = node.payload.node.label(id);
            cleared.push(match node.payload.derived().particle_role() {
                ParticleRole::Rule { spawns: true, .. } => {
                    format!("'{label}' became a spawner: its filter was removed")
                }
                _ => format!("'{label}' takes no filter: its filter was removed"),
            });
        }
        let notice = (!cleared.is_empty()).then(|| cleared.join(". "));
        ParticleEdits { edits, notice }
    }

    /// What resolves the conflicts `changes` may have made, once their
    /// edits are made, in each particle scene they reach: their winners
    /// win, the others' toggles are turned off or the others disabled
    /// (`coollab_formats::ui_graph::resolve_particle_conflicts`), and the
    /// notice lists each.
    fn particle_conflict_resolution(&self, changes: &ParticleChanges) -> Result<ParticleEdits> {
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
            let Some(parts) = self.translated_particle_scene(scene)? else {
                continue;
            };
            for turn_off in parts.resolve(self, &changes.winners) {
                turned_off.push(self.describe(&turn_off));
                edits.push(match turn_off {
                    TurnOff::Drive { node, role } => Edit::SetSlotValue {
                        id: node.into(),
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
        Ok(ParticleEdits { edits, notice })
    }

    /// What placing the rule `rule` declares in the particle scene `scene` would turn off,
    /// and which columns of the Tables of its population and its Table
    /// spawners it would write over.
    pub fn placing_rule(&self, scene: SceneId, rule: &Arc<RuleDeclaration>) -> Result<PlacingRule> {
        let Some(mut parts) = self.translated_particle_scene(scene)? else {
            return Ok(PlacingRule::default());
        };
        parts.ui_graph.nodes.push(ui_graph::UiNode::new(
            imagined_node(),
            "",
            StoredKind::placing_rule(IMAGINED_RULE),
        ));
        let imagined = HeldRule {
            declaration: rule.clone(),
            reflection: RuleReflection::Pending { last: None },
        };
        parts.rules.insert(IMAGINED_RULE, Ok(imagined));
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
    /// of another kind, or one that does not load.
    pub fn overridden_columns(&self, scene: SceneId) -> Vec<ColumnOverride<NodeId>> {
        (self.entries().particle_scenes.get(&scene))
            .map(|particles| particles.overridden_columns().to_vec())
            .unwrap_or_default()
    }

    /// The hints about the particle scene `scene`'s system; none for a scene
    /// of another kind, or one that does not load.
    pub fn particle_hints(&self, scene: SceneId) -> Vec<ParticleHint> {
        (self.entries().particle_scenes.get(&scene))
            .map(|particles| particles.hints().to_vec())
            .unwrap_or_default()
    }

    /// The highest minimum rate the rules of the particle scene `scene`'s
    /// system ask for, which it steps at least at, whatever its minimum
    /// rate input says; `None` when none asks, or for a scene of another
    /// kind, or one that does not load.
    pub fn particle_rules_min_rate(&self, scene: SceneId) -> Option<FrequencyValue> {
        (self.entries().particle_scenes.get(&scene))?.rules_min_rate()
    }

    /// What a filter in the particle scene `scene` may name as its sources,
    /// each with its label: its Tables of particles, its spawner rules and
    /// its packs holding any. None for a scene of another kind, or one that
    /// does not load.
    pub fn particle_sources(&self, scene: SceneId) -> Vec<(NodeId, String)> {
        let Some(particles) = self.entries().particle_scenes.get(&scene) else {
            return Vec::new();
        };
        (particles.sources().iter())
            .map(|source| (*source, self.label_of(*source)))
            .collect()
    }

    /// Whether the UiNode `id` takes a filter: a rule spawning nothing, a
    /// pack, or a renderer, of a particle scene.
    pub fn takes_a_filter(&self, id: NodeId) -> bool {
        (self.node(id)).is_some_and(|node| node.payload.derived().particle_role().takes_a_filter())
    }

    /// The particle scene `scene` as its system is told from; `None` for a
    /// scene of another kind.
    pub(crate) fn translated_particle_scene(
        &self,
        scene: SceneId,
    ) -> Result<Option<TranslatedParticleScene>> {
        let Some(settings) = self
            .scene(scene)
            .and_then(EntryInProject::particle_settings)
        else {
            return Ok(None);
        };
        let ui_graph = self.to_ui_graph(scene)?;
        let rules = (self.entries())
            .particle_rules(ui_graph.nodes.iter().filter_map(|node| node.kind().rule()));
        Ok(Some(TranslatedParticleScene {
            ui_graph,
            rules,
            settings,
        }))
    }

    /// The project's copy of the renderer drawing the particles of a particle scene placing none
    /// ([`default_particle_renderer`]), which the convergence copies once a particle scene needs
    /// it ([`Self::converge_owned_nodes_and_tables`]); `None` while the project holds none.
    pub(crate) fn implicit_renderer_copy(&self) -> Option<SceneId> {
        let renderer = default_particle_renderer().entry_id().ok()?;
        (self.copies_and_tables())
            .find(|(_, scene)| scene.origin().and_then(Origin::entry) == Some(&renderer))
            .map(|(id, _)| id)
    }

    /// The label of `node`, or its id once it is gone.
    pub fn label_of(&self, node: NodeId) -> String {
        self.node(node).map_or_else(
            || node.to_string(),
            |held| held.payload.node.label(node).into_owned(),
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

/// A particle scene of the document, translated: what its system is told from, beside what the
/// document derives.
pub(crate) struct TranslatedParticleScene {
    pub ui_graph: UiGraph,
    pub rules: ParticleRules,
    pub settings: ParticleSceneSettings,
}

impl TranslatedParticleScene {
    /// It, placing the scenes and particle scenes of `document`.
    pub fn parts<'a>(&'a self, document: &'a Document) -> ParticleSceneParts<'a> {
        ParticleSceneParts {
            ui_graph: &self.ui_graph,
            scenes: document.compilable_scenes(),
            rules: &self.rules,
            packs: &document.entries().particle_scenes,
            settings: self.settings,
        }
    }

    fn resolve(&self, document: &Document, winners: &BTreeSet<NodeId>) -> Vec<TurnOff> {
        resolve_particle_conflicts(self.parts(document), winners)
    }

    fn overridden_columns(&self, document: &Document) -> Vec<ColumnOverride<NodeId>> {
        overridden_columns(self.parts(document))
    }
}
