//! A scene of the project, whatever its kind: a node graph the user authors,
//! or a leaf - an ISF, an image - that nodes run. Every kind has a name, tags
//! and, unless the user authored it, the origin it came from. See
//! `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::{AssetId, GraphNode, NodeId};
use compiler_frontend::scene_library::{DefinitionSource, LibraryEntry, LibraryEntryId};
use egui_noodle::{Graph, Wire};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub struct Scene {
    pub(super) name: String,
    /// What it is filed under: what folders are for the user - `"Clips/Day 1"`.
    pub(super) tags: BTreeSet<String>,
    /// Whether it takes the newer version of its origin as soon as there is
    /// one, rather than offering it.
    pub(super) follows_origin: bool,
    /// `None` for what the user authored, moved in or linked: nothing to
    /// update it from.
    pub(super) origin: Option<Origin>,
    pub(super) content: SceneContent,
}

pub enum SceneContent {
    Graph(GraphScene),
    Leaf(Leaf),
}

/// A node graph the user authors, as the canvas shows it.
pub struct GraphScene {
    /// Where it sits among the graphs: listed by increasing order.
    pub(super) order: f64,
    pub(super) graph: Graph<GraphNode, NodeId>,
    /// Every wire the document holds in the scene, those the graph hides
    /// included - into an input its node no longer declares - so they come
    /// back with their input.
    pub(super) stored_wires: BTreeSet<Wire<NodeId>>,
}

/// What a scene with no graph inside runs, its files named as assets of the
/// project so nothing it reads stays where it came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Leaf {
    Isf(IsfLeaf),
    /// No input, the image as its output.
    Image(ImageLeaf),
}

/// An ISF as one block: its vertex shader inline, its IMPORTED images as
/// assets, never listed on their own.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct IsfLeaf {
    pub source: String,
    pub vertex_shader: Option<String>,
    /// The asset each IMPORTED `PATH` loads.
    pub imported: BTreeMap<String, AssetId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImageLeaf {
    pub asset: AssetId,
}

/// A leaf scene as it travels: what an edit adds, what the clipboard carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LeafScene {
    pub name: String,
    pub origin: Option<Origin>,
    pub leaf: Leaf,
}

/// Where a scene that was not authored comes from, and what it held then:
/// its origin holding something else is an update to offer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Placed from a library: one of the copies no list shows.
    Library {
        entry: LibraryEntryId,
        #[serde(with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        content_hash: u64,
    },
    /// Imported from a file of the user's.
    File {
        path: PathBuf,
        #[serde(with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        content_hash: u64,
    },
}

/// A version of what a scene came from: what adding or updating it brings.
#[derive(Clone, Debug)]
pub struct NewVersion {
    pub origin: Origin,
    pub source: DefinitionSource,
}

impl Scene {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn tags(&self) -> &BTreeSet<String> {
        &self.tags
    }

    pub fn follows_origin(&self) -> bool {
        self.follows_origin
    }

    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }

    pub fn leaf(&self) -> Option<&Leaf> {
        match &self.content {
            SceneContent::Leaf(leaf) => Some(leaf),
            SceneContent::Graph(_) => None,
        }
    }

    pub fn graph_scene(&self) -> Option<&GraphScene> {
        match &self.content {
            SceneContent::Graph(graph) => Some(graph),
            SceneContent::Leaf(_) => None,
        }
    }

    /// Whether the user brought it in, rather than placed it from a library:
    /// what the Project lists.
    pub fn is_imported(&self) -> bool {
        self.leaf().is_some() && !matches!(self.origin, Some(Origin::Library { .. }))
    }
}

impl GraphScene {
    /// Read-only. Every change goes through an [`Edit`](super::Edit).
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        &self.graph
    }
}

impl Leaf {
    /// The files a node running it reads.
    pub fn assets(&self) -> Vec<AssetId> {
        match self {
            Leaf::Isf(isf) => isf.imported.values().copied().collect(),
            Leaf::Image(image) => vec![image.asset],
        }
    }

    /// The same leaf, each asset named through `rename`.
    pub fn with_assets_renamed(mut self, rename: impl Fn(AssetId) -> AssetId) -> Self {
        match &mut self {
            Leaf::Isf(isf) => {
                for asset in isf.imported.values_mut() {
                    *asset = rename(*asset);
                }
            }
            Leaf::Image(image) => image.asset = rename(image.asset),
        }
        self
    }
}

impl Origin {
    /// Of what the scene held when it came in.
    pub fn content_hash(&self) -> u64 {
        match self {
            Origin::Library { content_hash, .. } | Origin::File { content_hash, .. } => {
                *content_hash
            }
        }
    }

    /// The library entry it was placed from, if it was.
    pub fn entry(&self) -> Option<&LibraryEntryId> {
        match self {
            Origin::Library { entry, .. } => Some(entry),
            Origin::File { .. } => None,
        }
    }
}

impl NewVersion {
    /// What a library entry holds; `None` for a builtin, which is never
    /// copied.
    pub fn of_entry(entry: &LibraryEntry) -> Option<Self> {
        let source = entry.definition.source()?.clone();
        let origin = Origin::Library {
            entry: entry.id.clone(),
            content_hash: source.content_hash(),
        };
        Some(Self { origin, source })
    }

    /// What the user's file at `path` holds: `source`.
    pub fn of_file(path: PathBuf, source: DefinitionSource) -> Self {
        let origin = Origin::File {
            path,
            content_hash: source.content_hash(),
        };
        Self { origin, source }
    }
}
