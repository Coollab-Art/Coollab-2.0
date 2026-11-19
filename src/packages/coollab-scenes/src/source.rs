//! What a scene read from a file, or built in, holds, whatever its format:
//! its source, which knows the files it reads, located as its holder locates
//! them - what a library entry holds, what an import brings and what a
//! project copies (`208-Project Assets.md`, `214-Scene Formats.md`). A
//! built-in scene reads no file: its source is its id.

use compiler::data_graph::DataGraph;
use coollab_formats::BuiltInSource;
use image_file::ImageSource;
use isf::IsfSource;
use scene_format::{FileOnDisk, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::{BoundTypes, Interface};
use std::convert::Infallible;
use std::path::Path;
use strum::{EnumDiscriminants, EnumIter, IntoEnumIterator};
use table::TableSource;
use tasks::TaskContext;
use utils::{Error, Result, StableHasher, user_error};

/// A scene's source, by format: the closed set of formats Coollab reads files
/// of, and the scenes it defines in Rust, which read none. Each variant's
/// type, and what it does, is its format's; [`Format`] names the variants,
/// which `FileSource::read` dispatches on.
// TODO(Scenes) named for the files it reads, it holds the built-in scenes
// too: `FormatSource`? The editor's `SceneSource::File`, `file_source` and
// `Edit::AddFileScene` would follow.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    EnumDiscriminants,
)]
#[strum_discriminants(name(Format), derive(EnumIter))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileSource<Location> {
    Isf(IsfSource<Location>),
    Image(ImageSource<Location>),
    Table(TableSource<Location>),
    BuiltIn(BuiltInSource),
}

impl<Location> FileSource<Location> {
    /// The same source, each file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<FileSource<To>, E> {
        Ok(match self {
            FileSource::Isf(isf) => FileSource::Isf(isf.try_map_files(locate)?),
            FileSource::Image(image) => FileSource::Image(image.try_map_files(locate)?),
            FileSource::Table(table) => FileSource::Table(table.try_map_files(locate)?),
            FileSource::BuiltIn(built_in) => FileSource::BuiltIn(built_in.clone()),
        })
    }

    /// Each file it reads, by name.
    pub fn files_by_name(&self) -> Box<dyn Iterator<Item = (&str, &Location)> + '_> {
        match self {
            FileSource::Isf(isf) => Box::new(isf.files_by_name()),
            FileSource::Image(image) => Box::new(image.files_by_name()),
            FileSource::Table(table) => Box::new(table.files_by_name()),
            FileSource::BuiltIn(_) => Box::new(std::iter::empty()),
        }
    }
}

impl FileSource<FileOnDisk> {
    /// What tells a version from another: a change to what it holds or to the
    /// bytes of a file it reads changes it, moving the files does not. Stored
    /// in projects: a change to how a source serializes changes every stored
    /// hash, and offers each library copy as an update, which is accepted
    /// (`224-Scenes as Called Functions.md`).
    #[expect(
        clippy::unwrap_used,
        reason = "a source of strings and optional integers, whose maps are keyed by strings, always serializes"
    )]
    pub fn version_hash(&self) -> u64 {
        let Ok(hashes) = self.try_map_files(|_, file| Ok::<_, Infallible>(file.content_hash));
        let mut hasher = StableHasher::new();
        serde_json::to_writer(&mut hasher, &hashes).unwrap();
        hasher.finish()
    }

    /// The format of the file at `path`, told from its name; `None` for a
    /// format we don't read.
    pub fn format_of(path: &Path) -> Option<Format> {
        Format::iter().find(|format| format.recognizes(path))
    }
}

impl Format {
    fn recognizes(self, path: &Path) -> bool {
        match self {
            Format::Isf => IsfSource::<FileOnDisk>::recognizes(path),
            Format::Image => ImageSource::<FileOnDisk>::recognizes(path),
            Format::Table => TableSource::<FileOnDisk>::recognizes(path),
            Format::BuiltIn => BuiltInSource::recognizes(path),
        }
    }

    /// What a file of it is, to the user; `None` for a format of no file.
    fn description(self) -> Option<&'static str> {
        match self {
            Format::Isf => Some("an ISF (`.fs`)"),
            Format::Image => Some("an image"),
            Format::Table => Some("a table (`.csv`)"),
            Format::BuiltIn => None,
        }
    }
}

/// Dispatches to the format of the file: `FileSource` reads any format
/// Coollab knows.
impl SceneFormat for FileSource<FileOnDisk> {
    fn recognizes(path: &Path) -> bool {
        Self::format_of(path).is_some()
    }

    fn read(path: &Path) -> Result<Self> {
        let format = Self::format_of(path).ok_or_else(|| {
            let formats: Vec<&str> = Format::iter().filter_map(Format::description).collect();
            user_error!("'{}' is not a file of a format we read", path.display())
                .fix(format!("import {}", formats.join(" or ")))
        })?;
        Ok(match format {
            Format::Isf => FileSource::Isf(IsfSource::read(path)?),
            Format::Image => FileSource::Image(ImageSource::read(path)?),
            Format::Table => FileSource::Table(TableSource::read(path)?),
            Format::BuiltIn => FileSource::BuiltIn(BuiltInSource::read(path)?),
        })
    }

    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        match self {
            FileSource::Isf(isf) => isf.interface(),
            FileSource::Image(image) => image.interface(),
            FileSource::Table(table) => table.interface(),
            FileSource::BuiltIn(built_in) => built_in.interface(),
        }
    }

    async fn build_graph(
        &self,
        scene_name: &str,
        bound_types: &BoundTypes,
        task: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        match self {
            FileSource::Isf(isf) => isf.build_graph(scene_name, bound_types, task).await,
            FileSource::Image(image) => image.build_graph(scene_name, bound_types, task).await,
            FileSource::Table(table) => table.build_graph(scene_name, bound_types, task).await,
            FileSource::BuiltIn(built_in) => {
                built_in.build_graph(scene_name, bound_types, task).await
            }
        }
    }
}
