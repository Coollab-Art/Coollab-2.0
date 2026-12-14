//! Bringing the user's files into a project: a file of a format we read
//! becomes a scene of it, an audio file what the project hears, and a folder
//! brings its files under folders named after its own. Reading and moving run off the UI thread; what they
//! produce is added by `project.add_imported`, in one undo step. See
//! `208-Project Assets.md`.

use crate::document::{Asset, AssetFile, AssetId, FileContent};
use compiler::ModulePath;
use coollab_scenes::{CopySource, Format};
use scene_format::{EntryMetadata, FileFormat, FileOnDisk, entry_of_sidecar};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use slots::LibraryEntryId;
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// What becomes of a file bigger than the user's limit
/// (`import_ask_above_in_megabytes`): the user's choice, asked for when
/// importing one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// Into the project, the original to the recycle bin: for a video just
    /// downloaded.
    Move,
    Copy,
    /// Left where it is, the project linking to it.
    Link,
}

/// A scene made from a file, filed under `folder`.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportedScene {
    pub name: String,
    pub folder: Option<String>,
    /// What the file and its sidecar say of it.
    pub metadata: EntryMetadata,
    pub content: ImportedContent,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportedContent {
    /// What the file at `path` holds, copied in afterwards as a library
    /// entry's files are - an image, an ISF with what it reads - and offering
    /// its updates; with the entries its inputs place as default functions and
    /// the modules it imports, which its code says (`FileContent::declarations`).
    Copied {
        path: PathBuf,
        source: CopySource<FileOnDisk>,
        default_functions: Vec<LibraryEntryId>,
        #[schemars(with = "Vec<String>")]
        imports: Vec<ModulePath>,
    },
    /// A file of a format reading no other - an image, a video, a table -
    /// already where the project reads it: moved into its assets, or linked;
    /// its source reading it as that asset. Nothing to update it from.
    Placed {
        asset: (AssetId, Asset),
        source: CopySource<AssetId>,
    },
}

/// An audio file made what the project hears (`AudioSource::File`).
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportedAudio {
    pub name: String,
    /// Copied in afterwards, moved in or linked, as the import's mode says.
    pub asset: (AssetId, Asset),
}

#[cfg(not(target_arch = "wasm32"))]
/// A file the user picked, or found in a folder they picked.
pub struct Candidate {
    path: PathBuf,
    /// The folders it sits in, under the one picked: `"Clips/Day 1"`.
    folder: Option<String>,
    size_in_bytes: u64,
    becomes: Becomes,
}

/// What a file brought in becomes.
#[derive(Clone, Copy)]
enum Becomes {
    Scene(Format),
    /// What the project hears.
    AudioSource,
}

impl Candidate {
    /// Whether what to do with it is asked: an audio file or a scene kept as
    /// its one file (`Format::is_kept_as_its_file`), bigger than
    /// `limit_in_bytes`. The others are copied.
    fn is_asked_about(&self, limit_in_bytes: u64) -> bool {
        let kept_as_its_file = match self.becomes {
            Becomes::Scene(format) => format.is_kept_as_its_file(),
            Becomes::AudioSource => true,
        };
        kept_as_its_file && self.size_in_bytes > limit_in_bytes
    }
}

/// A file an import asks about.
pub struct LargeFile {
    pub path: PathBuf,
    pub size_in_bytes: u64,
}

#[cfg(not(target_arch = "wasm32"))]
/// The files of `paths` that can be imported - of a format we read, folders
/// walked - and, as warnings, why each other one is not: a format we don't
/// read, an audio file after the first since a project hears one, a file that
/// can't be read. What the OS or a sync client added to a folder, and what a
/// file of a format we read reads beside it (an ISF's `.vs`, a sidecar), are
/// neither.
pub fn find_candidates(paths: &[PathBuf]) -> (Vec<Candidate>, Vec<Error>) {
    let (mut candidates, mut not_imported) = (Vec::new(), Vec::new());
    let mut hears_one = false;
    for picked in paths {
        // Named after the folders from the one picked down, that one included.
        let base = picked.parent().unwrap_or(picked);
        let shown = |path: &Path| {
            path.strip_prefix(base)
                .unwrap_or(path)
                .display()
                .to_string()
        };
        let files: Vec<PathBuf> = if picked.is_dir() {
            let mut files = Vec::new();
            for entry in walkdir::WalkDir::new(picked) {
                match entry {
                    Ok(entry) => {
                        if entry.file_type().is_file()
                            && !utils::is_os_or_sync_metadata(entry.path())
                        {
                            files.push(entry.into_path());
                        }
                    }
                    Err(error) => {
                        let path = error.path().map(shown).unwrap_or_default();
                        not_imported.push(
                            Error::from(error)
                                .context(format!("'{path}' could not be read"))
                                .fix("check you can open it"),
                        );
                    }
                }
            }
            files
        } else {
            vec![picked.clone()]
        };
        for path in files {
            let becomes = match CopySource::<FileOnDisk>::format_of(&path) {
                Some(format) => Becomes::Scene(format),
                None if is_audio_file(&path) && hears_one => {
                    not_imported.push(
                        user_error!("'{}' is a second song: a project plays one", shown(&path))
                            .fix("import the song you want on its own"),
                    );
                    continue;
                }
                None if is_audio_file(&path) => Becomes::AudioSource,
                None if entry_of_sidecar(&path).is_some_and(|entry| entry.is_file())
                    || coollab_scenes::is_read_by_the_file_beside(&path) =>
                {
                    continue;
                }
                None => {
                    not_imported.push(
                        user_error!("'{}' is of a format Coollab does not read", shown(&path))
                            .fix("convert it to an image, a video, a song, a CSV table, an ISF shader (.fs) or a Brick (.clbbrick)"),
                    );
                    continue;
                }
            };
            let size_in_bytes = match std::fs::metadata(&path) {
                Ok(metadata) => metadata.len(),
                Err(error) => {
                    not_imported.push(
                        Error::from(error)
                            .context(format!("'{}' could not be read", shown(&path)))
                            .fix("check you can open it"),
                    );
                    continue;
                }
            };
            hears_one |= matches!(becomes, Becomes::AudioSource);
            let folder = path
                .parent()
                .and_then(|folder| folder.strip_prefix(base).ok())
                .filter(|folder| !folder.as_os_str().is_empty())
                .map(|folder| folder.to_string_lossy().replace('\\', "/"));
            candidates.push(Candidate {
                path,
                folder,
                size_in_bytes,
                becomes,
            });
        }
    }
    (candidates, not_imported)
}

#[cfg(not(target_arch = "wasm32"))]
/// The files an import did not bring in, as one warning: those that failed
/// first, then those left out, each saying why.
pub fn not_imported_warning(failed: Vec<Error>, left_out: Vec<Error>) -> Option<Error> {
    let not_imported: Vec<Error> = failed.into_iter().chain(left_out).collect();
    let headline = match not_imported.len() {
        1 => "a file was not imported".to_owned(),
        count => format!("{count} files were not imported"),
    };
    Error::merged(headline, not_imported)
}

#[cfg(not(target_arch = "wasm32"))]
fn is_audio_file(path: &Path) -> bool {
    utils::extension_lowercase(path)
        .is_some_and(|extension| control::AUDIO_FILE_EXTENSIONS.contains(&extension.as_str()))
}

#[cfg(not(target_arch = "wasm32"))]
/// The candidates that may be linked or moved in rather than copied: the
/// ones to ask about.
pub fn large(candidates: &[Candidate], limit_in_bytes: u64) -> Vec<LargeFile> {
    candidates
        .iter()
        .filter(|candidate| candidate.is_asked_about(limit_in_bytes))
        .map(|candidate| LargeFile {
            path: candidate.path.clone(),
            size_in_bytes: candidate.size_in_bytes,
        })
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
/// Brings each candidate into the project in `folder`: read with the files it
/// reads, then copied in like a library entry's files (`BringInAssetFiles`) -
/// or, for an audio file or a scene kept as its one file
/// (`Format::is_kept_as_its_file`) bigger than `limit_in_bytes`, moved in now
/// or linked, as `large_files` says. An error for each that could not be,
/// once all were tried.
pub fn import(
    candidates: Vec<Candidate>,
    folder: &Path,
    limit_in_bytes: u64,
    large_files: ImportMode,
    machine_id: &str,
) -> (Vec<ImportedScene>, Option<ImportedAudio>, Vec<Error>) {
    let (mut scenes, mut audio) = (Vec::new(), None);
    let mut errors = Vec::new();
    for candidate in candidates {
        let mode = if candidate.is_asked_about(limit_in_bytes) {
            large_files
        } else {
            ImportMode::Copy
        };
        let result = match candidate.becomes {
            Becomes::Scene(format) => import_scene(&candidate, format, folder, mode, machine_id)
                .map(|scene| scenes.push(scene)),
            Becomes::AudioSource => import_audio(&candidate.path, folder, mode, machine_id)
                .map(|imported| audio = Some(imported)),
        };
        if let Err(error) = result {
            errors.push(error.context(format!("could not import '{}'", candidate.path.display())));
        }
    }
    (scenes, audio, errors)
}

#[cfg(not(target_arch = "wasm32"))]
fn import_scene(
    candidate: &Candidate,
    format: Format,
    folder: &Path,
    mode: ImportMode,
    machine_id: &str,
) -> Result<ImportedScene> {
    let (metadata, content) = scene_content(&candidate.path, format, folder, mode, machine_id)?;
    Ok(ImportedScene {
        name: file_stem(&candidate.path)?,
        folder: candidate.folder.clone(),
        metadata,
        content,
    })
}

#[cfg(not(target_arch = "wasm32"))]
/// What the scene of the file at `path` holds, and what its file and its
/// sidecar say of it.
fn scene_content(
    path: &Path,
    format: Format,
    folder: &Path,
    mode: ImportMode,
    machine_id: &str,
) -> Result<(EntryMetadata, ImportedContent)> {
    format.verify_importable()?;
    // TODO(Assets) a linked file is hashed for nothing: its hash is dropped below.
    let source = CopySource::read(path)?;
    let (metadata, default_functions, imports) = FileContent::declarations(path, &source)?;
    let file = match (mode, format.is_kept_as_its_file()) {
        (ImportMode::Link, true) => AssetFile::linked(path, folder, machine_id)?,
        (ImportMode::Move, true) => AssetFile::stored_like(path),
        // A format reading files beside its own is copied with them: never
        // asked about (`Candidate::is_asked_about`), it only lands here when
        // a caller forces a mode.
        (ImportMode::Copy, _) | (ImportMode::Link | ImportMode::Move, false) => {
            let content = ImportedContent::Copied {
                path: path.to_owned(),
                source,
                default_functions,
                imports,
            };
            return Ok((metadata, content));
        }
    };
    let content_hash = (source.files_by_name().next())
        .and_then(|(_, file)| file.content_hash)
        .with_internal_context(|| format!("'{}' was read without its hash", path.display()))?;
    let id = AssetId::new()?;
    let asset = Asset {
        file,
        copy_from: None,
        content_hash: (mode == ImportMode::Move).then_some(content_hash),
        revision: 0,
        refreshed_by: None,
    };
    if mode == ImportMode::Move {
        move_file(path, &asset.path_in(folder, id))?;
    }
    let source = source.map_files(|_, _| id);
    Ok((
        metadata,
        ImportedContent::Placed {
            asset: (id, asset),
            source,
        },
    ))
}

#[cfg(not(target_arch = "wasm32"))]
/// The audio file at `path` as an asset the project stores - copied in
/// afterwards (`BringInAssetFiles`), or moved in now - or links.
fn import_audio(
    path: &Path,
    folder: &Path,
    mode: ImportMode,
    machine_id: &str,
) -> Result<ImportedAudio> {
    let content_hash = || {
        utils::hash_file(path)?.with_context(|| format!("there is no file '{}'", path.display()))
    };
    let id = AssetId::new()?;
    let asset = match mode {
        ImportMode::Copy => Asset::stored(path, Some(content_hash()?), 0, None),
        ImportMode::Move => {
            let asset = Asset {
                file: AssetFile::stored_like(path),
                copy_from: None,
                content_hash: Some(content_hash()?),
                revision: 0,
                refreshed_by: None,
            };
            move_file(path, &asset.path_in(folder, id))?;
            asset
        }
        ImportMode::Link => Asset {
            file: AssetFile::linked(path, folder, machine_id)?,
            copy_from: None,
            content_hash: None,
            revision: 0,
            refreshed_by: None,
        },
    };
    Ok(ImportedAudio {
        name: utils::display_filename(path),
        asset: (id, asset),
    })
}

/// Moves the file at `from` to `to`: renamed on one volume, else copied and
/// the original sent to the recycle bin.
#[cfg(not(target_arch = "wasm32"))]
fn move_file(from: &Path, to: &Path) -> Result<()> {
    utils::create_parent_folder(to)?;
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)
        .with_context(|| format!("could not copy '{}' into the project", from.display()))?;
    trash::delete(from).with_context(|| {
        format!(
            "copied '{}' into the project, but could not move the original to the recycle bin",
            from.display()
        )
    })
}

#[cfg(not(target_arch = "wasm32"))]
/// The name of the scene made from the file at `path`: its file name without
/// the extension.
fn file_stem(path: &Path) -> Result<String> {
    path.file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .with_internal_context(|| format!("'{}' has no name", path.display()))
}
