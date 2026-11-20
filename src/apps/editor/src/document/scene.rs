//! A scene of the project, whatever its format: a node graph the user authors,
//! an ISF, an image, a built-in one. Every kind has a name, tags and, unless the user authored
//! it, the origin it came from; a scene read from a file locates the files it
//! reads at assets of the project, so nothing it reads stays where it came
//! from. See `211-Scenes and Library Copies.md` and `208-Project Assets.md`.

use super::{AssetId, GraphNode, NodeId, ProjectedPlug};
use coollab_scenes::{FormatSource, SceneInLibrary, SceneInLibraryId};
use egui_noodle::{Graph, InPin, Wire};
use scene_format::FileOnDisk;
use serde::{Deserialize, Serialize};
use slots::Conversion;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::path::PathBuf;
use table::AuthoredTable;

/// A scene as the project holds it; its graph as the canvas shows it by
/// default.
pub struct SceneInProject<G = GraphSource> {
    pub(super) name: String,
    /// What it is filed under: what folders are for the user - `"Clips/Day 1"`.
    pub(super) tags: BTreeSet<String>,
    /// Whether it takes the newer version of its origin as soon as there is
    /// one, rather than offering it.
    pub(super) follows_origin: bool,
    /// `None` for what the user authored, moved in or linked: nothing to
    /// update it from.
    pub(super) origin: Option<Origin>,
    pub(super) source: SceneSource<G>,
}

/// What a scene is made of: a graph and a table are the editor's own,
/// mergeable structures; a file's source is what its format holds, replaced
/// whole, its files located at the project's assets - a built-in scene's, its
/// id, reading no file. Generic over the form of its graph:
/// parsed as the canvas shows it (`GraphSource`), or as the Loro document
/// holds it, its UiNodes unparsed (`store::StoredGraph`). Not generic over
/// where files are, as a library's sources are: only the project holds
/// graphs today. See `214-Scene Formats.md`.
pub enum SceneSource<G = GraphSource> {
    Graph(G),
    Format(FormatSource<AssetId>),
    AuthoredTable(AuthoredTable),
}

/// A node graph the user authors, as the canvas shows it.
pub struct GraphSource {
    /// Where it sits among the graphs: listed by increasing order.
    pub(super) order: f64,
    pub(super) graph: Graph<GraphNode, NodeId>,
    /// Every wire the document holds in the scene, those the graph hides
    /// included - into an input its UiNode no longer declares - so they come
    /// back with their input.
    pub(super) stored_wires: BTreeSet<Wire<NodeId>>,
    /// The conversion the user chose on each wire the document holds that
    /// has one, by its input.
    pub(super) conversions: BTreeMap<InPin<NodeId>, Conversion>,
    /// What each wire shown takes to plug, by its input: derived with the
    /// UiNodes' placements.
    pub(super) plugs: BTreeMap<InPin<NodeId>, ProjectedPlug>,
}

/// A format scene, as it travels: what an edit adds, what the clipboard
/// carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PortableScene {
    pub name: String,
    pub origin: Option<Origin>,
    pub source: FormatSource<AssetId>,
}

/// Where a scene that was not authored comes from, and what it held then:
/// its origin holding something else is an update to offer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Placed from a library: one of the copies no list shows.
    Library {
        entry: SceneInLibraryId,
        /// `FormatSource::version_hash`.
        #[serde(with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        version_hash: u64,
    },
    /// Imported from a file of the user's.
    File {
        path: PathBuf,
        /// `FormatSource::version_hash`.
        #[serde(with = "utils::hash_as_string")]
        #[schemars(with = "String")]
        version_hash: u64,
    },
}

/// A version of what a scene came from: what adding or updating it brings.
#[derive(Clone, Debug)]
pub struct NewVersion {
    pub origin: Origin,
    pub source: FormatSource<FileOnDisk>,
}

impl<G> SceneInProject<G> {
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

    /// Its source, for a format scene; `None` for a graph or an authored
    /// table.
    pub fn format_source(&self) -> Option<&FormatSource<AssetId>> {
        self.source.format_source()
    }

    pub fn graph_source(&self) -> Option<&G> {
        match &self.source {
            SceneSource::Graph(graph) => Some(graph),
            SceneSource::Format(_) | SceneSource::AuthoredTable(_) => None,
        }
    }

    /// Its table, for an authored one.
    pub fn table(&self) -> Option<&AuthoredTable> {
        match &self.source {
            SceneSource::AuthoredTable(table) => Some(table),
            SceneSource::Graph(_) | SceneSource::Format(_) => None,
        }
    }

    /// The files a UiNode running it reads.
    pub fn assets(&self) -> Vec<AssetId> {
        self.format_source()
            .map(|source| source.files_by_name().map(|(_, asset)| *asset).collect())
            .unwrap_or_default()
    }

    /// Whether the Project lists it: a scene UiNodes place - a format scene
    /// or an authored table - not placed from a library.
    pub fn is_listed_in_project(&self) -> bool {
        self.graph_source().is_none() && !matches!(self.origin, Some(Origin::Library { .. }))
    }
}

impl<G> SceneSource<G> {
    /// Its source, for a format scene.
    pub fn format_source(&self) -> Option<&FormatSource<AssetId>> {
        match self {
            SceneSource::Graph(_) | SceneSource::AuthoredTable(_) => None,
            SceneSource::Format(source) => Some(source),
        }
    }
}

impl GraphSource {
    pub(super) fn new(order: f64) -> Self {
        Self {
            order,
            graph: Graph::new(),
            stored_wires: BTreeSet::new(),
            conversions: BTreeMap::new(),
            plugs: BTreeMap::new(),
        }
    }

    /// Read-only. Every change goes through an [`Edit`](super::Edit).
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        &self.graph
    }

    /// The conversion the user chose on the wire into `to`; `None` while
    /// every part is at its default.
    pub fn conversion(&self, to: InPin<NodeId>) -> Option<&Conversion> {
        self.conversions.get(&to)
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
    /// The `FormatSource::version_hash` of what the scene held when it came in.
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
        let origin = Origin::Library {
            entry: entry.id.clone(),
            version_hash: entry.version_hash(),
        };
        Self {
            origin,
            source: entry.source().clone(),
        }
    }

    /// What the user's file at `path` holds.
    pub fn of_file(path: PathBuf, source: FormatSource<FileOnDisk>) -> Self {
        let origin = Origin::File {
            path,
            version_hash: source.version_hash(),
        };
        Self { origin, source }
    }
}
