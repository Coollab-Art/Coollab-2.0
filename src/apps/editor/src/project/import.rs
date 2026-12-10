//! Bringing the user's files into a project: an image becomes an image scene,
//! an ISF an ISF scene, and a folder brings its files under folders named
//! after its own. Reading and moving run off the UI thread; what they
//! produce is added by `project.add_imported`, in one undo step. See
//! `208-Project Assets.md`.

use crate::document::{Asset, AssetFile, AssetId, FileContent};
use compiler::ModulePath;
use coollab_scenes::{CopySource, Format};
use scene_format::{EntryMetadata, FileFormat, FileOnDisk, read_sidecar_of};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use slots::LibraryEntryId;
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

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
pub struct Imported {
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
    /// An image already where the project reads it: moved into its assets,
    /// or linked. Nothing to update it from.
    Placed { asset: (AssetId, Asset) },
}

#[cfg(not(target_arch = "wasm32"))]
/// A file the user picked, or found in a folder they picked.
pub struct Candidate {
    path: PathBuf,
    /// The folders it sits in, under the one picked: `"Clips/Day 1"`.
    folder: Option<String>,
    size_in_bytes: u64,
    format: Format,
}

#[cfg(not(target_arch = "wasm32"))]
/// The files of `paths` that can be imported - images and ISFs, folders
/// walked - and those that can't.
pub fn find_candidates(paths: &[PathBuf]) -> Result<(Vec<Candidate>, Vec<PathBuf>)> {
    let (mut candidates, mut skipped) = (Vec::new(), Vec::new());
    for picked in paths {
        let files: Vec<PathBuf> = if picked.is_dir() {
            walkdir::WalkDir::new(picked)
                .into_iter()
                .filter_map(|entry| entry.ok())
                .filter(|entry| entry.file_type().is_file())
                .map(|entry| entry.into_path())
                .collect()
        } else {
            vec![picked.clone()]
        };
        // Named after the folders from the one picked down, that one included.
        let base = picked.parent().unwrap_or(picked);
        for path in files {
            let Some(format) = CopySource::<FileOnDisk>::format_of(&path) else {
                skipped.push(path);
                continue;
            };
            let folder = path
                .parent()
                .and_then(|folder| folder.strip_prefix(base).ok())
                .filter(|folder| !folder.as_os_str().is_empty())
                .map(|folder| folder.to_string_lossy().replace('\\', "/"));
            let size_in_bytes = std::fs::metadata(&path)
                .with_context(|| format!("could not read '{}'", path.display()))?
                .len();
            candidates.push(Candidate {
                path,
                folder,
                size_in_bytes,
                format,
            });
        }
    }
    Ok((candidates, skipped))
}

#[cfg(not(target_arch = "wasm32"))]
/// The candidates bigger than `limit_in_bytes`: the ones to ask about.
pub fn large(candidates: &[Candidate], limit_in_bytes: u64) -> Vec<PathBuf> {
    candidates
        .iter()
        .filter(|candidate| candidate.size_in_bytes > limit_in_bytes)
        .map(|candidate| candidate.path.clone())
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
/// Brings each candidate into the project in `folder`: an ISF read with the
/// files it reads, an image hashed, both copied in afterwards like a library
/// entry's files (`BringInAssetFiles`) - or for an image bigger than
/// `limit_in_bytes`, moved in now or linked, as `large_files` says. An error
/// for each that could not be, once all were tried.
pub fn import(
    candidates: Vec<Candidate>,
    folder: &Path,
    limit_in_bytes: u64,
    large_files: ImportMode,
    machine_id: &str,
) -> Result<Vec<Imported>> {
    let mut imported = Vec::new();
    let mut errors = Vec::new();
    for candidate in candidates {
        let mode = if candidate.size_in_bytes > limit_in_bytes {
            large_files
        } else {
            ImportMode::Copy
        };
        let result = file_stem(&candidate.path).and_then(|name| {
            let (metadata, content) = import_content(&candidate, folder, mode, machine_id)?;
            Ok(Imported {
                name,
                folder: candidate.folder.clone(),
                metadata,
                content,
            })
        });
        match result {
            Ok(scene) => imported.push(scene),
            Err(error) => errors
                .push(error.context(format!("could not import '{}'", candidate.path.display()))),
        }
    }
    match Error::merged("some files could not be imported", errors) {
        Some(error) if imported.is_empty() => Err(error),
        // TODO(Assets) tell the user about the files that failed when others
        // made it in, rather than dropping the errors.
        _ => Ok(imported),
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// What the candidate's scene holds, and what its file and its sidecar say of it.
fn import_content(
    candidate: &Candidate,
    folder: &Path,
    mode: ImportMode,
    machine_id: &str,
) -> Result<(EntryMetadata, ImportedContent)> {
    let path = &candidate.path;
    let file = match (candidate.format, mode) {
        // TODO(Tables) a large CSV linked or moved in as an image is, and a
        // linked one followed by its version (no hash) rather than copied.
        (Format::Isf | Format::Table | Format::Brick, _) | (Format::Image, ImportMode::Copy) => {
            let source = CopySource::read(path)?;
            let (metadata, default_functions, imports) = FileContent::declarations(path, &source)?;
            let content = ImportedContent::Copied {
                path: path.clone(),
                source,
                default_functions,
                imports,
            };
            return Ok((metadata, content));
        }
        (Format::Image, ImportMode::Link) => AssetFile::linked(path, folder, machine_id)?,
        (Format::Image, ImportMode::Move) => AssetFile::stored_like(path),
        // A module comes in with the Bricks importing it, a hidden copy of the library's
        // (`Document::add_edits`): one imported alone would be no entry anything uses.
        (Format::Module, _) => {
            return Err(
                user_error!("'{}' is a module, which no node places", path.display()).fix(
                    "put it in the `Modules/` folder of your library, where Bricks import it from",
                ),
            );
        }
        (Format::BuiltIn, _) => {
            return Err(internal_error!(
                "'{}' imported as a built-in scene, which no file holds",
                path.display()
            ));
        }
    };
    let content_hash =
        utils::hash_file(path)?.with_context(|| format!("'{}' is gone", path.display()))?;
    let id = AssetId::new()?;
    let asset = Asset {
        file,
        copy_from: None,
        content_hash: (mode == ImportMode::Move).then_some(content_hash),
        revision: 0,
        refreshed_by: None,
    };
    // An image says nothing of itself: its sidecar may.
    let metadata = read_sidecar_of(path)?.unwrap_or_default().metadata;
    if mode == ImportMode::Move {
        move_file(path, &asset.path_in(folder, id))?;
    }
    Ok((metadata, ImportedContent::Placed { asset: (id, asset) }))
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
