//! What each commit, import, undo and rollback changed, as Loro reports it:
//! the containers and keys it touched, for the document to project only
//! those. See `242-Projection from Change Events.md`.

use loro::event::{Diff, DiffEvent};
use loro::{Index, LoroDoc, Subscription};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use utils::lock;

/// What changed since the document last projected, by the keys Loro names:
/// a scene, a node, a wire.
#[derive(Default)]
pub(super) struct Touched {
    /// A scene added, removed, or its own fields changed (its name, its
    /// order, its source): read whole again.
    pub scenes: BTreeSet<String>,
    /// By scene, the nodes added, removed or changed.
    pub nodes: BTreeMap<String, BTreeSet<String>>,
    /// By scene, the wires added or removed, by their key.
    pub wires: BTreeMap<String, BTreeSet<String>>,
    pub assets: bool,
    pub sessions: bool,
    pub missing: bool,
    /// Something this version doesn't place: read everything again.
    pub unknown: bool,
}

impl Touched {
    pub fn is_empty(&self) -> bool {
        self.scenes.is_empty()
            && self.nodes.is_empty()
            && self.wires.is_empty()
            && !self.assets
            && !self.sessions
            && !self.missing
            && !self.unknown
    }

    /// Notes what one event's diffs touched.
    fn note(&mut self, event: &DiffEvent<'_>) {
        for diff in &event.events {
            let path: Vec<&str> = diff
                .path
                .iter()
                .map(|(_, index)| match index {
                    Index::Key(key) => key.as_str(),
                    Index::Seq(_) | Index::Node(_) => "",
                })
                .collect();
            let updated: Vec<String> = match &diff.diff {
                Diff::Map(map) => map.updated.keys().map(|key| key.to_string()).collect(),
                _ => Vec::new(),
            };
            match path.as_slice() {
                ["scenes"] => self.scenes.extend(updated),
                ["scenes", scene] | ["scenes", scene, "tags", ..] => {
                    self.scenes.insert((*scene).to_owned());
                }
                ["scenes", scene, "nodes"] => self
                    .nodes
                    .entry((*scene).to_owned())
                    .or_default()
                    .extend(updated),
                ["scenes", scene, "nodes", node, ..] => {
                    self.nodes
                        .entry((*scene).to_owned())
                        .or_default()
                        .insert((*node).to_owned());
                }
                ["scenes", scene, "wires"] => self
                    .wires
                    .entry((*scene).to_owned())
                    .or_default()
                    .extend(updated),
                ["assets", ..] => self.assets = true,
                ["sessions", ..] => self.sessions = true,
                ["missing", ..] => self.missing = true,
                _ => self.unknown = true,
            }
        }
    }
}

/// What the document's Loro events touched, gathered as they come: Loro
/// calls back with diffs it lends, on the thread that committed or imported,
/// and the document takes them right after (`Document::project_touched`).
pub(super) struct ChangeEvents {
    touched: Arc<Mutex<Touched>>,
    _subscription: Subscription,
}

impl ChangeEvents {
    pub fn subscribe(loro: &LoroDoc) -> Self {
        let touched = Arc::new(Mutex::new(Touched::default()));
        let sink = touched.clone();
        let subscription = loro.subscribe_root(Arc::new(move |event| lock(&sink).note(&event)));
        Self {
            touched,
            _subscription: subscription,
        }
    }

    /// What was touched since the last take.
    pub fn take(&self) -> Touched {
        std::mem::take(&mut *lock(&self.touched))
    }
}
