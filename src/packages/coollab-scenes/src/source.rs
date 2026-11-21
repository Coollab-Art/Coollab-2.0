//! What an entry read from a file, or built in, holds, whatever its format:
//! its source, which knows the files it reads, located as its holder locates
//! them - what a library entry holds, what an import brings and what a
//! project copies (`208-Project Assets.md`, `214-Scene Formats.md`). A
//! built-in scene reads no file: its source is its id. An entry is a scene,
//! or a particle rule, which no scene is: it compiles only inside a particle
//! scene.

use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use coollab_formats::{BuiltInSource, ParticleRuleText};
use image_file::ImageSource;
use isf::IsfSource;
use scene_format::{FileFormat, FileOnDisk, ReadBy, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::Interface;
use std::convert::Infallible;
use std::path::Path;
use strum::{EnumDiscriminants, EnumIter, IntoEnumIterator};
use table::TableSource;
use tasks::TaskContext;
use utils::{Error, Result, StableHasher, internal_error, user_error};

/// An entry's source, by format: the closed set of formats Coollab reads
/// files of, and the scenes it defines in Rust, which read none. Each variant's
/// type, and what it does, is its format's; [`Format`] names the variants,
/// which `CopySource::read` dispatches on.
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
#[strum_discriminants(name(Format), derive(EnumIter, PartialOrd, Ord))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CopySource<Location> {
    Isf(IsfSource<Location>),
    Image(ImageSource<Location>),
    Table(TableSource<Location>),
    BuiltIn(BuiltInSource),
    ParticleRule(ParticleRuleText),
}

impl<Location> CopySource<Location> {
    /// The same source, each file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<CopySource<To>, E> {
        Ok(match self {
            CopySource::Isf(isf) => CopySource::Isf(isf.try_map_files(locate)?),
            CopySource::Image(image) => CopySource::Image(image.try_map_files(locate)?),
            CopySource::Table(table) => CopySource::Table(table.try_map_files(locate)?),
            CopySource::BuiltIn(built_in) => CopySource::BuiltIn(built_in.clone()),
            CopySource::ParticleRule(rule) => CopySource::ParticleRule(rule.clone()),
        })
    }

    /// Each file it reads, by name.
    pub fn files_by_name(&self) -> Box<dyn Iterator<Item = (&str, &Location)> + '_> {
        match self {
            CopySource::Isf(isf) => Box::new(isf.files_by_name()),
            CopySource::Image(image) => Box::new(image.files_by_name()),
            CopySource::Table(table) => Box::new(table.files_by_name()),
            CopySource::BuiltIn(_) | CopySource::ParticleRule(_) => Box::new(std::iter::empty()),
        }
    }

    /// Whether it is a scene, which compiles to a module of its own: not a
    /// particle rule.
    pub fn is_scene(&self) -> bool {
        match self {
            CopySource::Isf(_)
            | CopySource::Image(_)
            | CopySource::Table(_)
            | CopySource::BuiltIn(_) => true,
            CopySource::ParticleRule(_) => false,
        }
    }
}

impl CopySource<FileOnDisk> {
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
    /// The extensions of its files; none for a format of no file.
    pub fn extensions(self) -> Vec<&'static str> {
        match self {
            Format::Isf => IsfSource::<FileOnDisk>::extensions(),
            Format::Image => ImageSource::<FileOnDisk>::extensions(),
            Format::Table => TableSource::<FileOnDisk>::extensions(),
            Format::BuiltIn => Vec::new(),
            Format::ParticleRule => ParticleRuleText::extensions(),
        }
    }

    /// The other files one of its files may read (`FileFormat::reads`).
    pub fn reads(self) -> Vec<(&'static str, ReadBy)> {
        match self {
            Format::Isf => IsfSource::<FileOnDisk>::reads(),
            Format::Image => ImageSource::<FileOnDisk>::reads(),
            Format::Table => TableSource::<FileOnDisk>::reads(),
            Format::BuiltIn => Vec::new(),
            Format::ParticleRule => ParticleRuleText::reads(),
        }
    }

    /// Whether `path` is a file of it, by its extension.
    pub fn recognizes(self, path: &Path) -> bool {
        utils::extension_lowercase(path)
            .is_some_and(|extension| self.extensions().contains(&extension.as_str()))
    }

    /// What a file of it is, to the user; `None` for a format of no file.
    fn description(self) -> Option<&'static str> {
        match self {
            Format::Isf => Some("an ISF (`.fs`)"),
            Format::Image => Some("an image"),
            Format::Table => Some("a table (`.csv`)"),
            Format::BuiltIn => None,
            Format::ParticleRule => Some("a particle rule (`.clbparticlerule`)"),
        }
    }
}

/// Dispatches to the format of the file: `CopySource` reads any format
/// Coollab knows.
impl FileFormat for CopySource<FileOnDisk> {
    fn extensions() -> Vec<&'static str> {
        Format::iter().flat_map(Format::extensions).collect()
    }

    fn reads() -> Vec<(&'static str, ReadBy)> {
        Format::iter().flat_map(Format::reads).collect()
    }

    fn read(path: &Path) -> Result<Self> {
        let format = Self::format_of(path).ok_or_else(|| {
            let formats: Vec<&str> = Format::iter().filter_map(Format::description).collect();
            user_error!("'{}' is not a file of a format we read", path.display())
                .fix(format!("import {}", formats.join(" or ")))
        })?;
        Ok(match format {
            Format::Isf => CopySource::Isf(IsfSource::read(path)?),
            Format::Image => CopySource::Image(ImageSource::read(path)?),
            Format::Table => CopySource::Table(TableSource::read(path)?),
            Format::ParticleRule => CopySource::ParticleRule(ParticleRuleText::read(path)?),
            Format::BuiltIn => {
                return Err(internal_error!(
                    "'{}' read as a built-in scene, which no file holds",
                    path.display()
                ));
            }
        })
    }
}

/// A particle rule's interface is the pins of a UiNode placing it; it builds
/// no graph of its own: a particle scene compiles it with its other rules.
// TODO(Particles) a rule is no scene: a `SceneFormat` only scenes implement,
// the copy sources of scenes apart from the rules', once something other than
// this impl tells them apart.
impl SceneFormat for CopySource<FileOnDisk> {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        match self {
            CopySource::Isf(isf) => isf.interface(),
            CopySource::Image(image) => image.interface(),
            CopySource::Table(table) => table.interface(),
            CopySource::BuiltIn(built_in) => built_in.interface(),
            CopySource::ParticleRule(rule) => Ok((rule.interface()?, Vec::new())),
        }
    }

    async fn build_graph(
        &self,
        scene_name: &str,
        bound: &BoundSlots,
        task: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        match self {
            CopySource::Isf(isf) => isf.build_graph(scene_name, bound, task).await,
            CopySource::Image(image) => image.build_graph(scene_name, bound, task).await,
            CopySource::Table(table) => table.build_graph(scene_name, bound, task).await,
            CopySource::BuiltIn(built_in) => built_in.build_graph(scene_name, bound, task).await,
            CopySource::ParticleRule(_) => Err(internal_error!(
                "the particle rule '{scene_name}' compiled as a scene: only a particle scene compiles it"
            )),
        }
    }
}
