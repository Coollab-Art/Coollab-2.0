//! What a scene from a file holds, whatever its format, and what a library
//! entry or an import carries of it for a project to copy: its content, and the
//! files it reads with where they are and what they hold
//! (`208-Project Assets.md`, `214-Scene Formats.md`).

use scene_format::{NodeDefinition, Read, ResolvedFile, SceneFormat};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, user_error};

/// A scene's content, by format: the closed set of formats Coollab reads
/// files of. Each variant's type, and what it does, is its format's.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Content {
    Isf(isf::Shader),
    Image(image_file::ImageFile),
}

/// The formats, each reading its own files: what `Content::read` dispatches
/// on, listed once.
enum Format {
    Isf,
    Image,
}

impl Format {
    fn of(path: &Path) -> Option<Self> {
        if isf::Shader::is_file(path) {
            Some(Format::Isf)
        } else if image_file::ImageFile::is_file(path) {
            Some(Format::Image)
        } else {
            None
        }
    }
}

/// The format of every format Coollab reads files of: a file of any of them
/// reads into the variant of its own.
impl SceneFormat for Content {
    fn is_file(path: &Path) -> bool {
        Format::of(path).is_some()
    }

    fn read(path: &Path) -> Result<Read<Self>> {
        let format = Format::of(path).ok_or_else(|| {
            user_error!("'{}' is not a file of a format we read", path.display())
                .fix("import an ISF (`.fs`) or an image")
        })?;
        Ok(match format {
            Format::Isf => {
                let read = isf::Shader::read(path)?;
                Read {
                    content: Content::Isf(read.content),
                    files: read.files,
                }
            }
            Format::Image => {
                let read = image_file::ImageFile::read(path)?;
                Read {
                    content: Content::Image(read.content),
                    files: read.files,
                }
            }
        })
    }

    fn file_names(&self) -> Vec<String> {
        match self {
            Content::Isf(shader) => shader.file_names(),
            Content::Image(image) => image.file_names(),
        }
    }

    fn definition(
        &self,
        name: &str,
        files: &BTreeMap<String, ResolvedFile>,
    ) -> Result<(NodeDefinition, Vec<Error>)> {
        match self {
            Content::Isf(shader) => shader.definition(name, files),
            Content::Image(image) => image.definition(name, files),
        }
    }
}

/// A file a scene reads, where it is and what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImportedFile {
    /// Where it loads from: relative to where the runtime reads files from,
    /// or absolute.
    pub path: PathBuf,
    /// Of its bytes: what tells a changed file, and two scenes reading the
    /// same one, apart without reading it again.
    #[serde(with = "utils::hash_as_string")]
    #[schemars(with = "String")]
    pub content_hash: u64,
}

/// A scene as it was read: its content, and the files it reads, each found
/// and hashed. What a library entry holds for a project to copy, and what an
/// import brings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SceneSource {
    pub content: Content,
    /// By the names the content reads them by.
    pub files: BTreeMap<String, ImportedFile>,
}

impl SceneSource {
    /// The file at `path`, read with its format, its files hashed.
    pub fn read(path: &Path) -> Result<Self> {
        Self::from_read(<Content as SceneFormat>::read(path)?)
    }

    /// `read`, its files hashed.
    pub fn from_read(read: Read<Content>) -> Result<Self> {
        let files = read
            .files
            .into_iter()
            .map(|(name, path)| {
                let content_hash = utils::hash_file(&path)?
                    .with_context(|| format!("the file '{}' is not there", path.display()))?;
                Ok((name, ImportedFile { path, content_hash }))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            content: read.content,
            files,
        })
    }

    /// Of everything it reads: what tells a version from another.
    pub fn content_hash(&self) -> u64 {
        scene_format::content_hash(
            &self.content,
            self.files
                .iter()
                .map(|(name, file)| (name, file.content_hash)),
        )
    }

    /// The node running it, named `name`.
    pub fn definition(&self, name: &str) -> Result<(NodeDefinition, Vec<Error>)> {
        let files = self
            .files
            .iter()
            .map(|(name, file)| {
                (
                    name.clone(),
                    ResolvedFile {
                        path: file.path.clone(),
                        content_hash: Some(file.content_hash),
                    },
                )
            })
            .collect();
        self.content.definition(name, &files)
    }
}
