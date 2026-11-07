//! A scene of the project, whatever its format: a node graph the user authors,
//! an ISF, an image. Every kind has a name, tags and, unless the user authored
//! it, the origin it came from; a scene read from a file names the files it
//! reads as assets of the project, so nothing it reads stays where it came
//! from. See `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::{AssetId, GraphNode, NodeId};
use coollab_scenes::{Content, LibraryEntry, LibraryEntryId, SceneSource};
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
    /// The asset each file the content reads loads, by the name the content
    /// reads it by. Empty for a graph.
    pub(super) files: BTreeMap<String, AssetId>,
}

/// One variant per format. A graph is the editor's own, mergeable structure;
/// the others are what their format holds, replaced whole. See
/// `214-Scene Formats.md`.
pub enum SceneContent {
    Graph(GraphScene),
    Isf(isf::Shader),
    Image(image_file::ImageFile),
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

/// A scene read from a file as it travels: what an edit adds, what the
/// clipboard carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PortableScene {
    pub name: String,
    pub origin: Option<Origin>,
    pub content: Content,
    /// The asset each file the content reads loads, by name.
    pub files: BTreeMap<String, AssetId>,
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
    pub source: SceneSource,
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

    /// What its format holds, for a scene read from a file; `None` for a
    /// graph.
    pub fn content(&self) -> Option<Content> {
        self.content.file_content()
    }

    /// Whether it holds `content`, without cloning either.
    pub fn holds(&self, content: &Content) -> bool {
        self.content.holds(content)
    }

    pub fn graph_scene(&self) -> Option<&GraphScene> {
        match &self.content {
            SceneContent::Graph(graph) => Some(graph),
            SceneContent::Isf(_) | SceneContent::Image(_) => None,
        }
    }

    /// The assets the files it reads load, by the names it reads them by.
    pub fn files(&self) -> &BTreeMap<String, AssetId> {
        &self.files
    }

    /// The files a node running it reads.
    pub fn assets(&self) -> Vec<AssetId> {
        self.files.values().copied().collect()
    }

    /// Whether the user brought it in, rather than authored it here or placed
    /// it from a library: what the Project lists.
    pub fn is_imported(&self) -> bool {
        !self.content.has_editor() && !matches!(self.origin, Some(Origin::Library { .. }))
    }
}

impl SceneContent {
    /// Whether Coollab edits scenes of this format, as against reading them
    /// from a file.
    pub fn has_editor(&self) -> bool {
        match self {
            SceneContent::Graph(_) => true,
            SceneContent::Isf(_) | SceneContent::Image(_) => false,
        }
    }

    /// What its format holds, for a scene read from a file.
    pub fn file_content(&self) -> Option<Content> {
        match self {
            SceneContent::Graph(_) => None,
            SceneContent::Isf(shader) => Some(Content::Isf(shader.clone())),
            SceneContent::Image(image) => Some(Content::Image(image.clone())),
        }
    }

    pub fn from_file_content(content: Content) -> Self {
        match content {
            Content::Isf(shader) => SceneContent::Isf(shader),
            Content::Image(image) => SceneContent::Image(image),
        }
    }

    /// Whether this is `content`, without cloning either.
    pub fn holds(&self, content: &Content) -> bool {
        match (self, content) {
            (SceneContent::Isf(mine), Content::Isf(other)) => mine == other,
            (SceneContent::Image(mine), Content::Image(other)) => mine == other,
            (SceneContent::Graph(_) | SceneContent::Isf(_) | SceneContent::Image(_), _) => false,
        }
    }
}

impl GraphScene {
    /// Read-only. Every change goes through an [`Edit`](super::Edit).
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        &self.graph
    }
}

impl PortableScene {
    /// The same scene, each asset named through `rename`.
    pub fn with_assets_renamed(mut self, rename: impl Fn(AssetId) -> AssetId) -> Self {
        for asset in self.files.values_mut() {
            *asset = rename(*asset);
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
        let source = entry.source()?.clone();
        let origin = Origin::Library {
            entry: entry.id.clone(),
            content_hash: source.content_hash(),
        };
        Some(Self { origin, source })
    }

    /// What the user's file at `path` holds.
    pub fn of_file(path: PathBuf, source: SceneSource) -> Self {
        let origin = Origin::File {
            path,
            content_hash: source.content_hash(),
        };
        Self { origin, source }
    }
}
