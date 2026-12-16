//! What two sessions changed at once: the fields each set to a different
//! value since the version they both had. Loro merges them by itself and keeps
//! one value, chosen by the sessions' random ids, which nobody can predict -
//! so each is offered to the user to settle, with both values, never as a
//! winner (`207-Project Document and Sync.md`). And the cells of a Switcher
//! each filled with a clip of its own: the document keeps both, the Switcher
//! shows one, and the user settles which goes where; and the clips of a
//! Switcher left in no cell, one session filling a cell another removed the
//! layer or the column of, which the user moves or removes. Found here, kept
//! by the session that saw both sides (`project::Session`).

use super::switcher::SwitcherSource;
use super::{
    AuthoredIdMinter, Document, Edit, GridCell, HolderId, NodeId, PinAddress, SceneId,
    session_name, store,
};
use coollab_formats::{GridColumnId, LayerId};
use egui::Pos2;
use egui_noodle::InputId;
use loro::event::{Diff, DiffBatch};
use loro::{
    Container, ContainerID, Frontiers, ID, Index, LoroDoc, LoroValue, PeerID, ValueOrContainer,
    VersionVector,
};
use slots::prelude::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use utils::{OptionExt, Result, ResultExt};

/// What this session and another changed at once.
#[derive(Clone, Debug)]
pub enum Conflict {
    Field(Box<FieldConflict>),
    Cell(CellConflict),
    Orphan(OrphanConflict),
}

/// A field both this session and another set, each to its own value.
#[derive(Clone, Debug)]
pub struct FieldConflict {
    pub field: Field,
    /// Who else changed it: "Bob (laptop)".
    pub other: String,
    /// The value this session gave it, and the other one's; `Null` for a
    /// field one side removed.
    pub mine: LoroValue,
    pub theirs: LoroValue,
    /// Whether the document kept this session's value.
    pub kept_mine: bool,
    /// What gives the field the value the document did not keep; `None` for
    /// a field no edit sets, which can only be kept.
    pub use_other: Option<Edit>,
    /// `mine` and `theirs` as one short line each, for the merge review.
    pub mine_short: String,
    pub theirs_short: String,
}

/// A cell of a Switcher each session filled with a clip of its own: the document keeps both, and
/// the Switcher shows the clip of the smaller id.
#[derive(Clone, Debug, PartialEq)]
pub struct CellConflict {
    pub scene: SceneId,
    pub cell: GridCell,
    /// Who else filled it: "Bob (laptop)".
    pub other: String,
    /// The clip the Switcher shows.
    pub shown: NodeId,
    /// The clip it hides, which settling it by default moves away ([`CellSettlement::Move`]).
    pub hidden: NodeId,
}

/// How a [`CellConflict`] is settled, besides keeping both clips in the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CellSettlement {
    /// The default: the hidden clip moved to the nearest free cell of its layer, or to a new
    /// column when the row is full.
    Move,
    /// The clip shown removed: the hidden one shows.
    RemoveShown,
    /// The clip hidden removed.
    RemoveHidden,
}

/// A clip of a Switcher in no cell of it: one session filled a cell while another removed its
/// layer or its column. The document keeps it, and the grid shows it nowhere.
#[derive(Clone, Debug, PartialEq)]
pub struct OrphanConflict {
    pub scene: SceneId,
    pub clip: NodeId,
    /// Who else changed the Switcher: "Bob (laptop)".
    pub other: String,
}

/// How an [`OrphanConflict`] is settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OrphanSettlement {
    /// The default: the clip moved to a free cell of its layer - of the top layer when its own
    /// is gone - nearest its column when that is still there, or to a new column when the row is
    /// full.
    Move,
    Remove,
}

/// What a conflicting field is, as far as it can be told apart.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    NodePosition(NodeId),
    /// Whether the UiNode is enabled.
    NodeEnabled(NodeId),
    /// Which particles the UiNode's stages run on, or it draws.
    NodeFilter(NodeId),
    NodeResolutionScale(NodeId),
    /// Whether a function the UiNode outputs is read baked.
    NodeBake(NodeId),
    /// One field of what the UiNode is (`UiNodeKind`), by its key: its
    /// variant (`kind`), what it runs, an Input's label...
    NodeKind(NodeId, String),
    SlotValue(HolderId, InputId),
    /// Whether the pin is split.
    SplitPin(NodeId, PinAddress),
    SceneName(SceneId),
    SceneResolutionScale(SceneId),
    /// The cell of a Switcher's clip.
    ClipCell(NodeId),
    /// A field of a placement nested in an input that is no longer there, by its path in the
    /// document.
    OfGone(String),
    /// Anything else, by its path in the document.
    Other(String),
}

impl FieldConflict {
    /// Whose value the document kept and that value as one short line -
    /// `("yours", "[1.0,2.0]")` - then the same of the other one.
    pub fn kept_and_other(&self) -> ((String, &str), (String, &str)) {
        let mine = ("yours".to_owned(), self.mine_short.as_str());
        let theirs = (format!("{}'s", self.other), self.theirs_short.as_str());
        if self.kept_mine {
            (mine, theirs)
        } else {
            (theirs, mine)
        }
    }
}

/// The edit that gives `field`, at `path` in `loro`, the value `value`;
/// `None` for a field no edit sets.
fn edit_setting(
    loro: &LoroDoc,
    field: &Field,
    path: &[Index],
    value: LoroValue,
) -> Result<Option<Edit>> {
    Ok(Some(match field {
        Field::NodePosition(id) => Edit::MoveNode {
            id: *id,
            to: store::from_loro::<Pos2>(value)?,
        },
        // What the UiNode is now, that field set to `value`.
        Field::NodeKind(id, key) => {
            let kind_path = path.get(..path.len().saturating_sub(1)).unwrap_or_default();
            let Some(ValueOrContainer::Container(Container::Map(kind))) =
                loro.get_by_path(kind_path)
            else {
                return Ok(None);
            };
            Edit::SetKind {
                id: *id,
                kind: store::kind_with_field(kind.get_deep_value(), key, value)?,
            }
        }
        Field::NodeEnabled(id) => Edit::SetEnabled {
            id: *id,
            enabled: store::from_loro::<bool>(value)?,
        },
        Field::NodeFilter(id) => Edit::SetFilter {
            id: *id,
            filter: store::from_loro(value)?,
        },
        Field::NodeResolutionScale(id) => Edit::SetResolutionScale {
            id: *id,
            scale: store::from_loro(value)?,
        },
        Field::NodeBake(id) => Edit::SetBake {
            id: *id,
            bake: store::from_loro(value)?,
        },
        Field::SlotValue(id, input) => Edit::SetSlotValue {
            id: *id,
            input: *input,
            value: match value {
                LoroValue::Null => None,
                value => Some(store::from_loro::<Value>(value)?),
            },
        },
        Field::SplitPin(id, pin) => Edit::SetSplit {
            id: *id,
            pin: pin.clone(),
            split: value != LoroValue::Null,
        },
        Field::SceneName(id) => Edit::RenameScene {
            id: *id,
            name: store::from_loro::<String>(value)?,
        },
        Field::SceneResolutionScale(scene) => Edit::SetSceneResolutionScale {
            scene: *scene,
            scale: store::from_loro(value)?,
        },
        Field::ClipCell(id) => Edit::MoveClip {
            id: *id,
            to: store::from_loro(value)?,
        },
        Field::OfGone(_) | Field::Other(_) => return Ok(None),
    }))
}

impl Document {
    /// Merges other peers' updates in, like [`Self::import`], and answers
    /// what they and this session changed at once.
    pub(crate) fn import_finding_conflicts(
        &mut self,
        updates: &[Vec<u8>],
    ) -> Result<Vec<Conflict>> {
        let before = self.loro.oplog_vv();
        let before_frontiers = self.loro.oplog_frontiers();
        let shared_before = self.shared_cells();
        let orphaned_before = self.orphaned_clips();
        self.import(updates)?;
        let mut conflicts = self.conflicts_since(&before, &before_frontiers)?;
        let other = self.other_name(&before);
        let shared_now = self.shared_cells();
        let new_ones = (shared_now.into_iter()).filter(|shared| !shared_before.contains(shared));
        for (scene, cell, shown, hidden) in new_ones {
            // Of more than two, each hidden one is moved in turn, the shown one staying.
            for hidden in hidden {
                conflicts.push(Conflict::Cell(CellConflict {
                    scene,
                    cell,
                    other: other.clone(),
                    shown,
                    hidden,
                }));
            }
        }
        let orphaned_now = self.orphaned_clips();
        for (scene, clip) in orphaned_now.difference(&orphaned_before) {
            conflicts.push(Conflict::Orphan(OrphanConflict {
                scene: *scene,
                clip: *clip,
                other: other.clone(),
            }));
        }
        Ok(conflicts)
    }

    /// Each cell of a Switcher holding more than one clip, with the clip it shows and the others,
    /// by id. Not the cells gone from it, whose clips are orphaned ([`Self::orphaned_clips`]).
    fn shared_cells(&self) -> Vec<(SceneId, GridCell, NodeId, Vec<NodeId>)> {
        let mut shared = Vec::new();
        for (scene, entry) in &self.scenes {
            let Some(switcher) = entry.switcher_source() else {
                continue;
            };
            let mut hidden_in: BTreeMap<GridCell, Vec<NodeId>> = BTreeMap::new();
            for (clip, projected) in switcher.clips() {
                if switcher.clip_shown_in(projected.cell) != Some(*clip) {
                    hidden_in.entry(projected.cell).or_default().push(*clip);
                }
            }
            for (cell, hidden) in hidden_in {
                if let Some(shown) = switcher.clip_shown_in(cell)
                    && switcher.has_cell(cell)
                {
                    shared.push((*scene, cell, shown, hidden));
                }
            }
        }
        shared
    }

    /// Each clip of a Switcher in no cell of it, with its Switcher.
    fn orphaned_clips(&self) -> BTreeSet<(SceneId, NodeId)> {
        (self.scenes.iter())
            .filter_map(|(scene, entry)| Some((*scene, entry.switcher_source()?)))
            .flat_map(|(scene, switcher)| switcher.orphaned_clips().map(move |clip| (scene, clip)))
            .collect()
    }

    /// Who brought the changes merged in since `mine`, by the first that recorded it.
    fn other_name(&self, mine: &VersionVector) -> String {
        (self.loro.oplog_vv().iter())
            .filter(|(peer, end)| mine.get(peer).is_none_or(|known| known < *end))
            .find_map(|(peer, _)| self.person(&session_name(*peer)))
            .map_or_else(|| "Someone".to_owned(), |person| person.name.clone())
    }

    /// The edits settling `conflict` as `settlement` says, the document as it is now; a column it
    /// adds minted by `ids`.
    pub fn cell_settlement_edits(
        &self,
        conflict: &CellConflict,
        settlement: CellSettlement,
        ids: &mut AuthoredIdMinter,
    ) -> Result<Vec<Edit>> {
        let switcher = (self.switcher(conflict.scene))
            .context("the Switcher scene of this cell is no longer in the project")?;
        Ok(match settlement {
            CellSettlement::RemoveShown => vec![Edit::RemoveNode(conflict.shown)],
            CellSettlement::RemoveHidden => vec![Edit::RemoveNode(conflict.hidden)],
            CellSettlement::Move => {
                let from = (switcher.clips().get(&conflict.hidden))
                    .context("a clip of this cell is no longer in the project")?
                    .cell;
                let near = (switcher.settings().column_index(from.column))
                    .context("the column of this cell is no longer in the project")?;
                moving_to_a_free_cell(
                    conflict.scene,
                    switcher,
                    conflict.hidden,
                    from.layer,
                    Some(near),
                    ids,
                )
            }
        })
    }

    /// The edits settling `conflict` as `settlement` says, the document as it is now; a column it
    /// adds minted by `ids`.
    pub fn orphan_settlement_edits(
        &self,
        conflict: &OrphanConflict,
        settlement: OrphanSettlement,
        ids: &mut AuthoredIdMinter,
    ) -> Result<Vec<Edit>> {
        Ok(match settlement {
            OrphanSettlement::Remove => vec![Edit::RemoveNode(conflict.clip)],
            OrphanSettlement::Move => {
                let switcher = (self.switcher(conflict.scene))
                    .context("the Switcher scene of this clip is no longer in the project")?;
                let from = (switcher.clips().get(&conflict.clip))
                    .context("this clip is no longer in the project")?
                    .cell;
                let layer = if switcher.layers().contains_key(&from.layer) {
                    from.layer
                } else {
                    // The one drawn over the others: an arbitrary pick.
                    let top = switcher.stacked_layers().last().map(|(layer, _)| *layer);
                    (top.context("the Switcher has no layer to move this clip to"))
                        .fix("add a layer to the Switcher, or remove the clip")?
                };
                let near = switcher.settings().column_index(from.column);
                moving_to_a_free_cell(conflict.scene, switcher, conflict.clip, layer, near, ids)
            }
        })
    }

    /// What this session, at `mine`, and the changes imported since changed
    /// at once: the fields both sides set, to different values, since the
    /// version both had.
    fn conflicts_since(
        &self,
        mine: &VersionVector,
        mine_frontiers: &Frontiers,
    ) -> Result<Vec<Conflict>> {
        // The peers that brought changes, and the newest of each: what the
        // others had when they made them.
        let arrived: Vec<(PeerID, i32)> = self
            .loro
            .oplog_vv()
            .iter()
            .filter(|(peer, end)| mine.get(peer).is_none_or(|known| known < *end))
            .map(|(peer, end)| (*peer, *end))
            .collect();
        if arrived.is_empty() {
            return Ok(Vec::new());
        }
        let theirs_frontiers = Frontiers::from(
            arrived
                .iter()
                .map(|(peer, end)| ID::new(*peer, end - 1))
                .collect::<Vec<_>>(),
        );
        let theirs = self
            .loro
            .frontiers_to_vv(&theirs_frontiers)
            .internal_context("the changes merged in build on what the document lacks")?;
        let mut common = VersionVector::new();
        for (peer, counter) in mine.iter() {
            let common_counter = (*counter).min(theirs.get(peer).copied().unwrap_or(0));
            if common_counter > 0 {
                common.insert(*peer, common_counter);
            }
        }
        // Nothing of ours they lacked: whatever they changed, we had not.
        if common == *mine {
            return Ok(Vec::new());
        }
        let common = self.loro.vv_to_frontiers(&common);
        let ours = self
            .loro
            .diff(&common, mine_frontiers)
            .internal_context("could not read what this session changed")?;
        let others = self
            .loro
            .diff(&common, &theirs_frontiers)
            .internal_context("could not read what the others changed")?;
        self.both_set(&ours, &others, &self.other_name(mine))
    }

    /// The fields `ours` and `others` both set, to different values.
    fn both_set(&self, ours: &DiffBatch, others: &DiffBatch, other: &str) -> Result<Vec<Conflict>> {
        let others: HashMap<&ContainerID, &Diff> = others.iter().collect();
        let mut conflicts = Vec::new();
        for (container, diff) in ours.iter() {
            let (Diff::Map(mine), Some(Diff::Map(theirs))) = (diff, others.get(container)) else {
                continue;
            };
            for (key, mine_value) in &mine.updated {
                let Some(theirs_value) = theirs.updated.get(key) else {
                    continue;
                };
                let (mine_value, theirs_value) = (plain(mine_value), plain(theirs_value));
                if mine_value == theirs_value {
                    continue;
                }
                let path = self.path_of(container, key);
                let field = store::field_at(&self.loro, &path)?;
                let kept_mine = self.current_value(&path) == mine_value;
                let not_kept = if kept_mine {
                    theirs_value.clone()
                } else {
                    mine_value.clone()
                };
                conflicts.push(Conflict::Field(Box::new(FieldConflict {
                    use_other: edit_setting(&self.loro, &field, &path, not_kept)?,
                    field,
                    other: other.to_owned(),
                    kept_mine,
                    mine_short: short(&mine_value),
                    theirs_short: short(&theirs_value),
                    mine: mine_value,
                    theirs: theirs_value,
                })));
            }
        }
        Ok(conflicts)
    }

    /// What the field at `path` holds now.
    fn current_value(&self, path: &[Index]) -> LoroValue {
        match self.loro.get_by_path(path) {
            Some(ValueOrContainer::Value(value)) => value,
            _ => LoroValue::Null,
        }
    }

    /// The path of the field `key` of `container`, from the document's root.
    fn path_of(&self, container: &ContainerID, key: &str) -> Vec<Index> {
        let mut path: Vec<Index> = self
            .loro
            .get_path_to_container(container)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, index)| index)
            .collect();
        path.push(Index::Key(key.into()));
        path
    }
}

/// The edits moving the clip `clip` of the Switcher `scene` to the free cell of `layer` nearest
/// the column at `near` - the one on the right first on a tie, an arbitrary pick - the leftmost
/// for `None`, or to a new column when the row is full, minted by `ids`.
fn moving_to_a_free_cell(
    scene: SceneId,
    switcher: &SwitcherSource,
    clip: NodeId,
    layer: LayerId,
    near: Option<usize>,
    ids: &mut AuthoredIdMinter,
) -> Vec<Edit> {
    let columns = &switcher.settings().columns;
    let to = |column| GridCell { layer, column };
    let near = near.unwrap_or(0);
    let free = (0..columns.len())
        .flat_map(|distance| [Some(near + distance), near.checked_sub(distance)])
        .filter_map(|index| columns.get(index?))
        .map(|column| column.id)
        .find(|column| switcher.clips_in(to(*column)).next().is_none());
    match free {
        Some(column) => vec![Edit::MoveClip {
            id: clip,
            to: to(column),
        }],
        None => {
            let column: GridColumnId = ids.mint();
            vec![
                Edit::AddGridColumn {
                    scene,
                    id: column,
                    name: None,
                    order: switcher.order_after_last_column(),
                },
                Edit::MoveClip {
                    id: clip,
                    to: to(column),
                },
            ]
        }
    }
}

/// A map entry's value as a plain value; `Null` for one removed, or holding
/// a container.
fn plain(value: &Option<ValueOrContainer>) -> LoroValue {
    match value {
        Some(ValueOrContainer::Value(value)) => value.clone(),
        _ => LoroValue::Null,
    }
}

/// A value as one short line: what it is, not all of it.
fn short(value: &LoroValue) -> String {
    const LONGEST: usize = 60;
    let text = match value {
        LoroValue::Null => "removed".to_owned(),
        value => serde_json::to_string(value).unwrap_or_default(),
    };
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}
