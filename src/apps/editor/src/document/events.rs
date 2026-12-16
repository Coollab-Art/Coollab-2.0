//! What each commit, import, undo and rollback changed, as Loro reports it:
//! the containers and keys it touched, for the document to project only
//! those. See `242-Projection from Change Events.md`.

use super::store::{
    ASSETS, AUDIO, BRIDGE, CLIPS, CONTROL_READINGS, CONTROLLER_MAPPINGS, GRID_COLUMNS, HolderKind,
    LAYERS, MISSING, NODES, PLAYBACK, RENDERER, SCENES, SESSIONS, WIRES, wire_key_input,
};
use super::{HolderId, NodeId, SceneId};
use egui_noodle::InPin;
use loro::event::{Diff, DiffEvent};
use loro::{ContainerID, Index, LoroDoc, Subscription};
use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use utils::lock;

/// What changed since the document last projected, by the keys Loro names:
/// a scene, a UiNode, a wire.
#[derive(Default)]
pub(super) struct Touched {
    /// A scene added, removed, or its own fields changed (its name, its
    /// order, its source): read whole again.
    pub scenes: BTreeSet<SceneId>,
    /// By scene, the UiNodes added, removed or changed.
    pub nodes: BTreeMap<SceneId, BTreeSet<NodeId>>,
    /// By scene, the wires added, removed or changed, by the input they go
    /// into.
    pub wires: BTreeMap<SceneId, BTreeSet<InPin<NodeId>>>,
    /// The graphs whose placements held off their canvas changed: a renderer, or a step of a
    /// wire's bridge. A wire's own change may add or remove its bridge too.
    pub held: BTreeSet<SceneId>,
    /// By Switcher, what of its grid changed.
    pub switchers: BTreeMap<SceneId, TouchedSwitcher>,
    /// The authored tables whose rows - their cells, their order - changed.
    pub table_rows: BTreeSet<SceneId>,
    /// The scenes whose categories, keywords or description changed: only
    /// where the menus list them follows.
    pub metadata: BTreeSet<SceneId>,
    pub assets: bool,
    pub sessions: bool,
    pub missing: bool,
    pub controller_mappings: bool,
    pub control_readings: bool,
    /// How the project plays: its speed.
    pub playback: bool,
    /// Where the project's audio comes from.
    pub audio: bool,
    /// Something this version doesn't place: read everything again.
    pub unknown: bool,
}

impl Touched {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.only_nodes()
    }

    /// Whether nothing but UiNodes changed.
    pub fn only_nodes(&self) -> bool {
        let Self {
            scenes,
            nodes: _,
            wires,
            held,
            switchers,
            table_rows,
            metadata,
            assets,
            sessions,
            missing,
            controller_mappings,
            control_readings,
            playback,
            audio,
            unknown,
        } = self;
        scenes.is_empty()
            && wires.is_empty()
            && held.is_empty()
            && switchers.is_empty()
            && table_rows.is_empty()
            && metadata.is_empty()
            && !assets
            && !sessions
            && !missing
            && !controller_mappings
            && !control_readings
            && !playback
            && !audio
            && !unknown
    }

    /// Notes what one event's diffs touched. What it can't place - a path,
    /// a key or a kind of diff this version doesn't write - is `unknown`.
    fn note(&mut self, event: &DiffEvent<'_>) {
        for diff in &event.events {
            if self.note_diff(diff.path, &diff.diff).is_none() {
                self.unknown = true;
            }
        }
    }

    fn note_diff(&mut self, path: &[(ContainerID, Index)], diff: &Diff<'_>) -> Option<()> {
        let path: Vec<&str> = path
            .iter()
            .map(|(_, index)| match index {
                Index::Key(key) => key.as_str(),
                Index::Seq(_) | Index::Node(_) => "",
            })
            .collect();
        // Only asked for at the paths that hold maps.
        let updated = || -> Option<Vec<&str>> {
            match diff {
                Diff::Map(map) => Some(map.updated.keys().map(|key| &**key).collect()),
                _ => None,
            }
        };
        match path.as_slice() {
            [SCENES] => {
                for scene in updated()? {
                    self.scenes.insert(parse(scene)?);
                }
            }
            // A table's columns are what its interface is derived from.
            [SCENES, scene] | [SCENES, scene, "columns" | "column_order", ..] => {
                self.scenes.insert(parse(scene)?);
            }
            [SCENES, scene, GRID_COLUMNS, ..] => {
                self.switchers.entry(parse(scene)?).or_default().columns = true;
            }
            [SCENES, scene, kind @ (CLIPS | LAYERS)] => {
                let kind = HolderKind::of_key(kind)?;
                let holders = updated()?
                    .into_iter()
                    .map(|key| kind.holder(key).ok())
                    .collect::<Option<Vec<HolderId>>>()?;
                let switcher = self.switchers.entry(parse(scene)?).or_default();
                switcher.holders.extend(holders);
            }
            [SCENES, scene, kind @ (CLIPS | LAYERS), key, ..] => {
                let holder = HolderKind::of_key(kind)?.holder(key).ok()?;
                let switcher = self.switchers.entry(parse(scene)?).or_default();
                switcher.holders.insert(holder);
            }
            [SCENES, scene, "metadata", ..] => {
                self.metadata.insert(parse(scene)?);
            }
            [SCENES, scene, "rows" | "row_order", ..] => {
                self.table_rows.insert(parse(scene)?);
            }
            [SCENES, scene, NODES] => {
                let nodes = updated()?
                    .into_iter()
                    .map(parse)
                    .collect::<Option<Vec<NodeId>>>()?;
                self.nodes.entry(parse(scene)?).or_default().extend(nodes);
            }
            [SCENES, scene, NODES, node, ..] => {
                let node = parse(node)?;
                self.nodes.entry(parse(scene)?).or_default().insert(node);
            }
            [SCENES, scene, RENDERER, ..] | [SCENES, scene, WIRES, _, BRIDGE, ..] => {
                self.held.insert(parse(scene)?);
            }
            [SCENES, scene, WIRES] => {
                let inputs = updated()?
                    .into_iter()
                    .map(|key| wire_key_input(key).ok())
                    .collect::<Option<Vec<_>>>()?;
                self.wires.entry(parse(scene)?).or_default().extend(inputs);
            }
            // Its source, or its conversion.
            [SCENES, scene, WIRES, key, ..] => {
                let input = wire_key_input(key).ok()?;
                self.wires.entry(parse(scene)?).or_default().insert(input);
            }
            [ASSETS, ..] => self.assets = true,
            [SESSIONS, ..] => self.sessions = true,
            [MISSING, ..] => self.missing = true,
            [CONTROLLER_MAPPINGS, ..] => self.controller_mappings = true,
            [CONTROL_READINGS, ..] => self.control_readings = true,
            [PLAYBACK, ..] => self.playback = true,
            [AUDIO, ..] => self.audio = true,
            _ => return None,
        }
        Some(())
    }
}

/// What of a Switcher's grid changed.
#[derive(Default)]
pub(super) struct TouchedSwitcher {
    /// Its clips and its layers added, removed or changed.
    pub holders: BTreeSet<HolderId>,
    /// Its columns, which its layers' values follow: read whole again.
    pub columns: bool,
}

fn parse<T: FromStr>(key: &str) -> Option<T> {
    key.parse().ok()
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
        mem::take(&mut *lock(&self.touched))
    }

    /// Makes the next take read the whole document again: what a projection
    /// that failed half-way leaves to do.
    pub fn touch_everything(&self) {
        lock(&self.touched).unknown = true;
    }
}
