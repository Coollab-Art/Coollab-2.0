//! What a scene read from a file holds, whatever its format: its source, which
//! knows the files it reads, located as its holder locates them - what a
//! library entry holds, what an import brings and what a project copies
//! (`208-Project Assets.md`, `214-Scene Formats.md`).

use image_file::ImageSource;
use isf::IsfSource;
use compiler::Signature;
use runtime::operations::Module;
use scene_format::{FileOnDisk, SceneFormat};
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::path::Path;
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
    pub fn files_by_name(&self) -> Vec<(&str, &Location)> {
        match self {
            FileSource::Isf(isf) => isf
                .files
                .iter()
                .map(|(name, location)| (name.as_str(), location))
                .collect(),
            FileSource::Image(image) => image.files_by_name(),
        }
    }
}

impl FileSource<FileOnDisk> {
    /// Of what it holds and the bytes of the files it reads, not of where they
    /// are: what tells a version from another.
    pub fn content_hash(&self) -> u64 {
        let Ok(hashes) = self.try_map_files(|_, file| Ok::<_, Infallible>(file.content_hash));
        scene_format::content_hash(&hashes)
    }
}

/// The formats, each reading its own files: what `FileSource::read`
/// dispatches on, listed once.
enum Format {
    Isf,
    Image,
}

impl Format {
    fn of(path: &Path) -> Option<Self> {
        if IsfSource::<FileOnDisk>::recognizes(path) {
            Some(Format::Isf)
        } else if ImageSource::<FileOnDisk>::recognizes(path) {
            Some(Format::Image)
        } else {
            None
        }
    }
}

/// The format of every format Coollab reads files of: a file of any of them
/// reads into the variant of its own.
impl SceneFormat for FileSource<FileOnDisk> {
    fn recognizes(path: &Path) -> bool {
        Format::of(path).is_some()
    }

    fn read(path: &Path) -> Result<Self> {
        let format = Format::of(path).ok_or_else(|| {
            user_error!("'{}' is not a file of a format we read", path.display())
                .fix("import an ISF (`.fs`) or an image")
        })?;
        Ok(match format {
            Format::Isf => FileSource::Isf(IsfSource::read(path)?),
            Format::Image => FileSource::Image(ImageSource::read(path)?),
        })
    }

    fn signature(&self, name: &str) -> Result<(Signature, Vec<Error>)> {
        match self {
            FileSource::Isf(isf) => isf.signature(name),
            FileSource::Image(image) => image.signature(name),
        }
    }

    fn compile(&self, name: &str) -> Result<Module> {
        match self {
            FileSource::Isf(isf) => isf.compile(name),
            FileSource::Image(image) => image.compile(name),
        }
    }
}
