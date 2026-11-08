//! A scene of the project, whatever its format: a node graph the user authors,
//! an ISF, an image. Every kind has a name, tags and, unless the user authored
//! it, the origin it came from; a scene read from a file locates the files it
//! reads at assets of the project, so nothing it reads stays where it came
//! from. See `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::{AssetId, GraphNode, NodeId};
use coollab_scenes::{FileSource, SceneInLibrary, SceneInLibraryId};
use egui_noodle::{Graph, Wire};
use scene_format::FileOnDisk;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::convert::Infallible;
use std::path::PathBuf;

/// A scene as the project stores it.
pub struct SceneInProject {
    pub(super) name: String,
    /// What it is filed under: what folders are for the user - `"Clips/Day 1"`.
    pub(super) tags: BTreeSet<String>,
    /// Whether it takes the newer version of its origin as soon as there is
    /// one, rather than offering it.
    pub(super) follows_origin: bool,
    /// `None` for what the user authored, moved in or linked: nothing to
    /// update it from.
    pub(super) origin: Option<Origin>,
    pub(super) source: SceneSource,
}

/// What a scene is made of: a graph is the editor's own, mergeable
/// structure; a file's source is what its format holds, replaced whole, its
/// files located at the project's assets. Not generic over where files are,
/// as a library's sources are: only the project holds graphs today. See
/// `214-Scene Formats.md`.
pub enum SceneSource {
    Graph(GraphSource),
    File(FileSource<AssetId>),
}

/// A node graph the user authors, as the canvas shows it.
pub struct GraphSource {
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
    pub source: FileSource<AssetId>,
}

/// Where a scene that was not authored comes from, and what it held then:
/// its origin holding something else is an update to offer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Placed from a library: one of the copies no list shows.
    Library {
        entry: SceneInLibraryId,
        /// `FileSource::version_hash`.
        #[serde(rename = "content_hash", with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        version_hash: u64,
    },
    /// Imported from a file of the user's.
    File {
        path: PathBuf,
        /// `FileSource::version_hash`.
        #[serde(rename = "content_hash", with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        version_hash: u64,
    },
}

/// A version of what a scene came from: what adding or updating it brings.
#[derive(Clone, Debug)]
pub struct NewVersion {
    pub origin: Origin,
    pub source: FileSource<FileOnDisk>,
}

impl SceneInProject {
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

    /// Its source, for a scene read from a file; `None` for a graph.
    pub fn file_source(&self) -> Option<&FileSource<AssetId>> {
        self.source.file_source()
    }

    pub fn graph_source(&self) -> Option<&GraphSource> {
        match &self.source {
            SceneSource::Graph(graph) => Some(graph),
            SceneSource::File(_) => None,
        }
    }

    /// The files a node running it reads.
    pub fn assets(&self) -> Vec<AssetId> {
        self.file_source()
            .map(|source| {
                source
                    .files_by_name()
                    .into_iter()
                    .map(|(_, asset)| *asset)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether the user brought it in, rather than authored it here or placed
    /// it from a library: what the Project lists.
    pub fn is_imported(&self) -> bool {
        !self.source.has_editor() && !matches!(self.origin, Some(Origin::Library { .. }))
    }
}

impl SceneSource {
    /// Whether Coollab edits scenes of this format, as against reading them
    /// from a file.
    pub fn has_editor(&self) -> bool {
        match self {
            SceneSource::Graph(_) => true,
            SceneSource::File(_) => false,
        }
    }

    /// Its source, for a scene read from a file.
    pub fn file_source(&self) -> Option<&FileSource<AssetId>> {
        match self {
            SceneSource::Graph(_) => None,
            SceneSource::File(source) => Some(source),
        }
    }
}

impl GraphSource {
    /// Read-only. Every change goes through an [`Edit`](super::Edit).
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        &self.graph
    }
}

impl PortableScene {
    /// The same scene, each asset named through `rename`.
    pub fn with_assets_renamed(mut self, rename: impl Fn(AssetId) -> AssetId) -> Self {
        let Ok(source) = self
            .source
            .try_map_files(|_, asset| Ok::<_, Infallible>(rename(*asset)));
        self.source = source;
        self
    }
}

impl Origin {
    /// Of what the scene held when it came in.
    pub fn version_hash(&self) -> u64 {
        match self {
            Origin::Library { version_hash, .. } | Origin::File { version_hash, .. } => {
                *version_hash
            }
        }
    }

    /// The library entry it was placed from, if it was.
    pub fn entry(&self) -> Option<&SceneInLibraryId> {
        match self {
            Origin::Library { entry, .. } => Some(entry),
            Origin::File { .. } => None,
        }
    }
}

impl NewVersion {
    /// What a library entry holds.
    pub fn of_entry(entry: &SceneInLibrary) -> Self {
        let source = entry.source().clone();
        let origin = Origin::Library {
            entry: entry.id.clone(),
            version_hash: source.version_hash(),
        };
        Self { origin, source }
    }

    /// What the user's file at `path` holds.
    pub fn of_file(path: PathBuf, source: FileSource<FileOnDisk>) -> Self {
        let origin = Origin::File {
            path,
            version_hash: source.version_hash(),
        };
        Self { origin, source }
    }
}
