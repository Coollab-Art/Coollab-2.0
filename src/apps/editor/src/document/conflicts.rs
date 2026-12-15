//! What two sessions changed at once: the fields each set to a different
//! value since the version they both had. Loro merges them by itself and keeps
//! one value, chosen by the sessions' random ids, which nobody can predict -
//! so each is offered to the user to settle, with both values, never as a
//! winner (`207-Project Document and Sync.md`). Found here, kept by the
//! session that saw both sides (`project::Session`).

use super::{AuthoredId, Document, Edit, PinAddress, SceneId, session_name, store};
use egui::Pos2;
use egui_noodle::InputId;
use loro::event::{Diff, DiffBatch};
use loro::{
    Container, ContainerID, Frontiers, ID, Index, LoroDoc, LoroValue, PeerID, ValueOrContainer,
    VersionVector,
};
use slots::prelude::Value;
use std::collections::HashMap;
use utils::{OptionExt, Result, ResultExt};

/// A field both this session and another set, each to its own value.
#[derive(Clone, Debug)]
pub struct Conflict {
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

/// What a conflicting field is, as far as it can be told apart.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    NodePosition(AuthoredId),
    /// Whether the UiNode is enabled.
    NodeEnabled(AuthoredId),
    /// Which particles the UiNode's stages run on, or it draws.
    NodeFilter(AuthoredId),
    NodeResolutionScale(AuthoredId),
    /// Whether a function the UiNode outputs is read baked.
    NodeBake(AuthoredId),
    /// One field of what the UiNode is (`UiNodeKind`), by its key: its
    /// variant (`kind`), what it runs, an Input's label...
    NodeKind(AuthoredId, String),
    SlotValue(AuthoredId, InputId),
    /// Whether the pin is split.
    SplitPin(AuthoredId, PinAddress),
    SceneName(SceneId),
    SceneResolutionScale(SceneId),
    /// Anything else, by its path in the document.
    Other(String),
}

impl Conflict {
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
        Field::Other(_) => return Ok(None),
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
        self.import(updates)?;
        self.conflicts_since(&before, &before_frontiers)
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
        // Who they are, by the first that recorded it.
        let other = arrived
            .iter()
            .find_map(|(peer, _)| self.person(&session_name(*peer)))
            .map_or_else(|| "Someone".to_owned(), |person| person.name.clone());
        self.both_set(&ours, &others, &other)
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
                let field = store::field_at(&self.loro, &path);
                let kept_mine = self.current_value(&path) == mine_value;
                let not_kept = if kept_mine {
                    theirs_value.clone()
                } else {
                    mine_value.clone()
                };
                conflicts.push(Conflict {
                    use_other: edit_setting(&self.loro, &field, &path, not_kept)?,
                    field,
                    other: other.to_owned(),
                    kept_mine,
                    mine_short: short(&mine_value),
                    theirs_short: short(&theirs_value),
                    mine: mine_value,
                    theirs: theirs_value,
                });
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
