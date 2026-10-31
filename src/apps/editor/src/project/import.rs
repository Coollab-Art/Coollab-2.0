//! Bringing the user's files into a project: an image becomes an image scene,
//! an ISF an ISF scene, and a folder brings its files filed under tags named
//! after its folders. Reading and copying run off the UI thread; what they
//! produce is added by `project.add_imported`, in one undo step. See
//! `208-Project Assets.md`.

use crate::command::schema;
use crate::document::{Asset, AssetFile, AssetId, ImageScene, IsfScene, Origin, SceneId};
use compiler_frontend::isf_source::IsfSource;
use egui::Pos2;
use runtime::operations::image_file_extensions;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt};

/// What becomes of a file bigger than the user's limit
/// (`import_ask_above_in_megabytes`): the user's choice, asked for when
/// importing one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LargeFiles {
    /// Into the project, the original to the recycle bin: for a video just
    /// downloaded.
    Move,
    Copy,
    /// Left where it is, the project linking to it.
    Link,
}

/// Where the nodes of imported scenes go: dropped files land where they were
/// dropped.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceAt {
    pub scene: SceneId,
    /// Graph space: the first node's position.
    #[schemars(with = "schema::Xy")]
    pub at: Pos2,
}

/// A scene made from a file, with the assets it needs.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Imported {
    Image {
        scene: ImageScene,
        asset: (AssetId, Asset),
        tags: BTreeSet<String>,
    },
    Isf {
        scene: IsfScene,
        /// Its IMPORTED images.
        assets: BTreeMap<AssetId, Asset>,
        tags: BTreeSet<String>,
    },
}

#[cfg(not(target_arch = "wasm32"))]
/// A file the user picked, or found in a folder they picked.
pub struct Candidate {
    path: PathBuf,
    /// The folders it sits in, under the one picked: `"Clips/Day 1"`.
    tags: BTreeSet<String>,
    size_in_bytes: u64,
    is_isf: bool,
}

#[cfg(not(target_arch = "wasm32"))]
/// The files of `paths` that can be imported - images and ISFs, folders
/// walked - and those that can't.
pub fn find_candidates(paths: &[PathBuf]) -> Result<(Vec<Candidate>, Vec<PathBuf>)> {
    let images = image_file_extensions();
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
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_lowercase);
            let is_isf = extension.as_deref() == Some("fs");
            let is_image = extension
                .as_deref()
                .is_some_and(|extension| images.contains(&extension));
            if !is_isf && !is_image {
                skipped.push(path);
                continue;
            }
            let folder = path
                .parent()
                .and_then(|folder| folder.strip_prefix(base).ok())
                .filter(|folder| !folder.as_os_str().is_empty());
            let tags = folder
                .map(|folder| folder.to_string_lossy().replace('\\', "/"))
                .into_iter()
                .collect();
            let size_in_bytes = std::fs::metadata(&path)
                .with_context(|| format!("could not read '{}'", path.display()))?
                .len();
            candidates.push(Candidate {
                path,
                tags,
                size_in_bytes,
                is_isf,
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
/// Brings each candidate into the project in `folder`: an image copied into
/// its `assets` - or moved, or linked, when bigger than `limit_in_bytes` - and
/// an ISF read with the files it reads, which are copied in afterwards like a
/// library ISF's (`CopyAssetFiles`). An error for each that could not be,
/// once all were tried.
pub fn import(
    candidates: Vec<Candidate>,
    folder: &Path,
    limit_in_bytes: u64,
    large_files: LargeFiles,
) -> Result<Vec<Imported>> {
    let mut imported = Vec::new();
    let mut errors = Vec::new();
    for candidate in candidates {
        let result = if candidate.is_isf {
            import_isf(&candidate)
        } else {
            let mode = if candidate.size_in_bytes > limit_in_bytes {
                large_files
            } else {
                LargeFiles::Copy
            };
            import_image(&candidate, folder, mode)
        };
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
fn import_image(candidate: &Candidate, folder: &Path, mode: LargeFiles) -> Result<Imported> {
    let id = AssetId::new()?;
    let extension = candidate
        .path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let file = match mode {
        LargeFiles::Link => AssetFile::Linked {
            relative: pathdiff::diff_paths(&candidate.path, folder)
                .unwrap_or_else(|| candidate.path.clone()),
            absolute: std::path::absolute(&candidate.path)
                .with_context(|| format!("could not resolve '{}'", candidate.path.display()))?,
        },
        LargeFiles::Copy | LargeFiles::Move => AssetFile::Stored { extension },
    };
    let asset = Asset {
        file,
        origin: (mode == LargeFiles::Copy).then(|| candidate.path.clone()),
        content_hash: None,
        revision: 0,
    };
    let asset = match mode {
        LargeFiles::Link => asset,
        LargeFiles::Copy | LargeFiles::Move => {
            let target = folder.join(asset.path(id));
            let bytes = std::fs::read(&candidate.path)
                .with_context(|| format!("could not read '{}'", candidate.path.display()))?;
            persistence::write(&target, &bytes)?;
            if mode == LargeFiles::Move {
                trash::delete(&candidate.path).with_context(|| {
                    format!(
                        "copied '{}' into the project, but could not move the original to the recycle bin",
                        candidate.path.display()
                    )
                })?;
            }
            Asset {
                content_hash: Some(utils::stable_hash_of_bytes(&bytes)),
                ..asset
            }
        }
    };
    let name = file_name(&candidate.path)?;
    Ok(Imported::Image {
        scene: ImageScene {
            name,
            asset: id,
            origin: None,
        },
        asset: (id, asset),
        tags: candidate.tags.clone(),
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn import_isf(candidate: &Candidate) -> Result<Imported> {
    let name = file_name(&candidate.path)?;
    let text = std::fs::read_to_string(&candidate.path)
        .with_context(|| format!("could not read '{}'", candidate.path.display()))?;
    let folder = candidate
        .path
        .parent()
        .with_internal_context(|| format!("'{}' is in no folder", candidate.path.display()))?;
    let source = IsfSource::read_beside(folder, &name, &text)?;
    let mut assets = BTreeMap::new();
    let mut imported = BTreeMap::new();
    for (path, file) in &source.imported {
        let id = AssetId::new()?;
        let extension = file
            .path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_owned();
        assets.insert(
            id,
            Asset {
                file: AssetFile::Stored { extension },
                origin: Some(file.path.clone()),
                content_hash: Some(file.content_hash),
                revision: 0,
            },
        );
        imported.insert(path.clone(), id);
    }
    let scene = IsfScene {
        name,
        source: source.text.clone(),
        vertex_shader: source.vertex_shader.clone(),
        imported,
        origin: Origin::File {
            path: candidate.path.clone(),
            content_hash: source.content_hash(),
        },
    };
    Ok(Imported::Isf {
        scene,
        assets,
        tags: candidate.tags.clone(),
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn file_name(path: &Path) -> Result<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .with_internal_context(|| format!("'{}' has no name", path.display()))
}
