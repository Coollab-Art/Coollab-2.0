//! What two sessions changed at once: the fields each set to a different
//! value since the version they both had. Loro merges them by itself and keeps
//! one value, chosen by the sessions' random ids, which nobody can predict -
//! so each is offered to the user to settle, with both values, never as a
//! winner (`207-Project Document and Sync.md`).

use super::{AuthoredNode, Document, Edit, NodeId, SceneId, store};
use egui::Pos2;
use egui_noodle::InputId;
use loro::event::{Diff, DiffBatch};
use loro::{ContainerID, Frontiers, ID, Index, LoroValue, ValueOrContainer, VersionVector};
use std::collections::HashMap;
use utils::{OptionExt, Result, ResultExt};
use values::prelude::Value;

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
}

/// What a conflicting field is, as far as it can be told apart.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    NodePosition(NodeId),
    /// What the node is: what it runs, what is authored on it.
    Node(NodeId),
    PinValue(NodeId, InputId),
    SceneName(SceneId),
    /// Anything else, by its path in the document.
    Other(String),
}

impl Conflict {
    /// The edit that gives the field the value the document did not keep;
    /// `None` for a field no edit sets.
    pub fn edit_to_the_other(&self) -> Result<Option<Edit>> {
        let other = match self.kept_mine {
            true => self.theirs.clone(),
            false => self.mine.clone(),
        };
        Ok(Some(match &self.field {
            Field::NodePosition(id) => Edit::MoveNode {
                id: *id,
                to: store::from_loro::<Pos2>(other)?,
            },
            Field::Node(id) => Edit::SetAuthored {
                id: *id,
                authored: store::from_loro::<AuthoredNode>(other)?,
            },
            Field::PinValue(id, input) => Edit::SetPinValue {
                id: *id,
                input: *input,
                value: match other {
                    LoroValue::Null => None,
                    value => Some(store::from_loro::<Value>(value)?),
                },
            },
            Field::SceneName(id) => Edit::RenameScene {
                id: *id,
                name: store::from_loro::<String>(other)?,
            },
            Field::Other(_) => return Ok(None),
        }))
    }
}

impl Document {
    /// Merges other peers' updates in, like [`Self::import`], and keeps
    /// what they and this session changed at once for the user to settle.
    pub(crate) fn import_finding_conflicts(&mut self, updates: &[Vec<u8>]) -> Result<()> {
        let before = self.loro.oplog_vv();
        let before_frontiers = self.loro.oplog_frontiers();
        self.import(updates)?;
        for conflict in self.conflicts_since(&before, &before_frontiers)? {
            // A newer conflict on the same field replaces the older one.
            self.conflicts
                .retain(|(_, unsettled)| unsettled.field != conflict.field);
            self.conflicts_found += 1;
            self.conflicts.push((self.conflicts_found, conflict));
        }
        Ok(())
    }

    /// What this session and others changed at once, not settled yet, each
    /// with its id.
    pub fn conflicts(&self) -> &[(u64, Conflict)] {
        &self.conflicts
    }

    /// Settles the conflict `id`, answering it; `None` once settled.
    pub fn settle_conflict(&mut self, id: u64) -> Option<Conflict> {
        let index = self.conflicts.iter().position(|(found, _)| *found == id)?;
        Some(self.conflicts.remove(index).1)
    }

    /// What this session, at `mine`, and the changes imported since changed
    /// at once: the fields both sides set, to different values, since the
    /// version both had.
    fn conflicts_since(
        &self,
        mine: &VersionVector,
        mine_frontiers: &Frontiers,
    ) -> Result<Vec<Conflict>> {
        let after = self.loro.oplog_vv();
        // The newest change of each peer that brought some: what the others
        // had when they made them.
        let heads: Vec<ID> = after
            .iter()
            .filter(|(peer, end)| mine.get(peer).is_none_or(|known| known < end))
            .map(|(peer, end)| ID::new(*peer, end - 1))
            .collect();
        if heads.is_empty() {
            return Ok(Vec::new());
        }
        let theirs_frontiers = Frontiers::from(heads);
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
        let other = self.other_person(mine);
        Ok(self.both_set(&ours, &others, &other))
    }

    /// The fields `ours` and `others` both set, to different values.
    fn both_set(&self, ours: &DiffBatch, others: &DiffBatch, other: &str) -> Vec<Conflict> {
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
                let field = self.field(container, key);
                let kept = self.current_value(container, key);
                conflicts.push(Conflict {
                    field,
                    other: other.to_owned(),
                    kept_mine: kept == mine_value,
                    mine: mine_value,
                    theirs: theirs_value,
                });
            }
        }
        conflicts
    }

    /// What the field `key` of `container` holds now.
    fn current_value(&self, container: &ContainerID, key: &str) -> LoroValue {
        match self.loro.get_by_path(&self.path_of(container, key)) {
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

    /// What the field `key` of `container` is, told apart by its path:
    /// `scenes/<scene>/nodes/<node>/pos`, `.../pin_values/<input>`.
    fn field(&self, container: &ContainerID, key: &str) -> Field {
        let keys: Vec<String> = self
            .path_of(container, key)
            .iter()
            .map(|index| match index {
                Index::Key(key) => key.to_string(),
                Index::Seq(position) => position.to_string(),
                Index::Node(node) => format!("{node:?}"),
            })
            .collect();
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        let parsed = match keys.as_slice() {
            ["scenes", scene, "name"] => scene.parse().ok().map(Field::SceneName),
            ["scenes", _, "nodes", node, "pos"] => node.parse().ok().map(Field::NodePosition),
            ["scenes", _, "nodes", node, "authored"] => node.parse().ok().map(Field::Node),
            ["scenes", _, "nodes", node, "pin_values", input] => node
                .parse()
                .ok()
                .zip(input.parse().ok())
                .map(|(node, input)| Field::PinValue(node, InputId(input))),
            _ => None,
        };
        parsed.unwrap_or_else(|| Field::Other(keys.join("/")))
    }

    /// Who the other sessions merged in are, by the newest change of one
    /// this session had not seen: "Bob (laptop)", or "Someone".
    fn other_person(&self, mine: &VersionVector) -> String {
        self.loro
            .oplog_vv()
            .iter()
            .filter(|(peer, end)| mine.get(peer).is_none_or(|known| known < *end))
            .find_map(|(peer, _)| self.person(&format!("{peer:016x}")))
            .map_or_else(|| "Someone".to_owned(), |person| person.name.clone())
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
