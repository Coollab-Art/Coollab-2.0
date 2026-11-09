//! What a scene read from a file holds, whatever its format: its source, which
//! knows the files it reads, located as its holder locates them - what a
//! library entry holds, what an import brings and what a project copies
//! (`208-Project Assets.md`, `214-Scene Formats.md`).

use compiler::Signature;
use image_file::ImageSource;
use isf::IsfSource;
use runtime::operations::Module;
use scene_format::{FileOnDisk, SceneFormat};
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::path::Path;
use strum::{EnumIter, IntoEnumIterator};
use utils::{Error, Result, user_error};

/// A scene's source, by format: the closed set of formats Coollab reads files
/// of. Each variant's type, and what it does, is its format's.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileSource<Location> {
    Isf(IsfSource<Location>),
    Image(ImageSource<Location>),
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
        })
    }

    /// Each file it reads, by name.
    pub fn files_by_name(&self) -> Box<dyn Iterator<Item = (&str, &Location)> + '_> {
        match self {
            FileSource::Isf(isf) => Box::new(isf.files_by_name()),
            FileSource::Image(image) => Box::new(image.files_by_name()),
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
        utils::stable_hash(&serde_json::to_string(&hashes).unwrap())
    }

    /// The format of the file at `path`, told from its name; `None` for a
    /// format we don't read.
    pub fn format_of(path: &Path) -> Option<Format> {
        if IsfSource::<FileOnDisk>::recognizes(path) {
            Some(Format::Isf)
        } else if ImageSource::<FileOnDisk>::recognizes(path) {
            Some(Format::Image)
        } else {
            None
        }
    }
}

/// The formats, each reading its own files: what `FileSource::read`
/// dispatches on, listed once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter)]
pub enum Format {
    Isf,
    Image,
}

impl Format {
    /// What a file of it is, to the user.
    fn description(self) -> &'static str {
        match self {
            Format::Isf => "an ISF (`.fs`)",
            Format::Image => "an image",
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
            let formats: Vec<&str> = Format::iter().map(Format::description).collect();
            user_error!("'{}' is not a file of a format we read", path.display())
                .fix(format!("import {}", formats.join(" or ")))
        })?;
        Ok(match format {
            Format::Isf => FileSource::Isf(IsfSource::read(path)?),
            Format::Image => FileSource::Image(ImageSource::read(path)?),
        })
    }

    fn signature(&self, id_scope: &str) -> Result<(Signature, Vec<Error>)> {
        match self {
            FileSource::Isf(isf) => isf.signature(id_scope),
            FileSource::Image(image) => image.signature(id_scope),
        }
    }

    fn compile(&self, id_scope: &str) -> Result<(Module, Vec<Error>)> {
        match self {
            FileSource::Isf(isf) => isf.compile(id_scope),
            FileSource::Image(image) => image.compile(id_scope),
        }
    }
}
