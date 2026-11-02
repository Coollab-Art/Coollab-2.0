//! What a project folder holds, read and written off the UI thread:
//!
//! - `project.coollab`, which says the folder is a project, written once;
//! - `.coollab/sync/<session>/<n>.segment`: each session's changes, one
//!   record per command (`persistence::append_record`), in a new file every
//!   30 seconds of editing - a sync client uploads a file only once it stops
//!   changing;
//! - `.coollab/sync/<session>/heartbeat-<n>.json5`: that the session is still
//!   there, and the snapshots it holds (`sessions`);
//! - `.coollab/snapshots/<session>-<frontier>.loro`: the whole document as
//!   one session found it, never overwritten;
//! - `assets/<id>.<extension>`: the files the project stores, which its
//!   assets name (`208-Project Assets.md`).
//!
//! Opening merges every snapshot and every record - merging is idempotent, so
//! overlap is harmless - then writes one snapshot of it all, a
//! [`Consolidation`]: the files it covers are deleted once every live session
//! holds it, since a sync client can carry a deletion before the file that
//! replaces it. See `207-Project Document and Sync.md`.

use super::sessions::{Heartbeat, is_heartbeat, newest_heartbeat};
use crate::document::ASSETS_FOLDER;
use loro::{ExportMode, LoroDoc};
use persistence::Migration;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

pub const MANIFEST: &str = "project.coollab";
const MANIFEST_MIGRATIONS: &[Migration] = &[];

/// The layout of the document this build reads and writes: bumped by a
/// change older builds would misread. A project records the one it was
/// written with; one newer than this is refused rather than misread
/// (`207-Project Document and Sync.md`).
// TODO(Multi-User) the first bump brings the upgrade epoch: every session
// read-only while one migrates the snapshot and starts a fresh log (207).
pub const DOCUMENT_FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Tells two projects apart, whatever their folders are called.
    pub id: String,
    /// The [`DOCUMENT_FORMAT`] its document was written with. Locked per
    /// project, unlike the app's version: nobody edits it with an older
    /// format meanwhile.
    #[serde(default = "first_format")]
    pub format: u32,
}

impl Manifest {
    /// The manifest of a new project, of this build's format.
    pub fn new(id: String) -> Self {
        Self {
            id,
            format: DOCUMENT_FORMAT,
        }
    }
}

/// What a manifest from before formats were recorded holds.
fn first_format() -> u32 {
    1
}

/// Where this session appends its changes: its `index`th file.
pub fn segment(folder: &Path, session: &str, index: u32) -> PathBuf {
    sync_folder(folder)
        .join(session)
        .join(format!("{index}.segment"))
}

/// What holds the document: the sessions' segments, the snapshots.
pub fn coollab_folder(folder: &Path) -> PathBuf {
    folder.join(".coollab")
}

/// Where every session's folder of segments is.
pub fn sync_folder(folder: &Path) -> PathBuf {
    coollab_folder(folder).join("sync")
}

/// Whether `path` is a snapshot.
pub fn is_snapshot(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "loro")
}

/// The file a snapshot of `loro` is named: by its session and what it holds,
/// so two sessions never write the same one.
pub fn snapshot_name(loro: &LoroDoc) -> String {
    let frontiers = utils::stable_hash(&format!("{:?}", loro.oplog_frontiers()));
    format!("{}-{frontiers:016x}.loro", session(loro))
}

/// Whether `path` is a segment, rather than another file of its session.
pub fn is_segment(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "segment")
}

/// The session whose file - a segment, a heartbeat - `path` is.
pub fn session_of_file(path: &Path) -> Option<String> {
    Some(path.parent()?.file_name()?.to_string_lossy().into_owned())
}

fn snapshots_folder(folder: &Path) -> PathBuf {
    folder.join(".coollab").join("snapshots")
}

/// The session's name in the folder: its Loro peer id, drawn at random for
/// each session.
pub fn session(loro: &LoroDoc) -> String {
    format!("{:016x}", loro.peer_id())
}

/// Makes `folder` a project holding `snapshot`, if any, under its name.
/// Refuses a folder that already holds anything: a project is never written
/// over.
pub fn create(folder: &Path, manifest: &Manifest, snapshot: Option<(&str, &[u8])>) -> Result<()> {
    if folder.exists() && utils::dir_has_entries(folder)? {
        return Err(user_error!("'{}' is not empty", folder.display())
            .fix("choose a new folder, or an empty one"));
    }
    if let Some((name, snapshot)) = snapshot {
        // First, so a folder holding a manifest always holds the document.
        persistence::write(&snapshots_folder(folder).join(name), snapshot)?;
    }
    persistence::write(
        &folder.join(MANIFEST),
        &persistence::encode_versioned(MANIFEST_MIGRATIONS, manifest)?,
    )
}

/// Gives the project at `to` the files the one at `from` stores: moved when
/// `from` is going away, which is quick on one drive, copied otherwise.
pub fn bring_assets(from: &Path, to: &Path, moving: bool) -> Result<()> {
    let (source, target) = (from.join(ASSETS_FOLDER), to.join(ASSETS_FOLDER));
    if !source.is_dir() || (moving && std::fs::rename(&source, &target).is_ok()) {
        return Ok(());
    }
    std::fs::create_dir_all(&target)
        .with_context(|| format!("could not create '{}'", target.display()))?;
    for file in utils::dir_entries(&source)? {
        let name = file
            .file_name()
            .with_internal_context(|| format!("'{}' has no name", file.display()))?;
        std::fs::copy(&file, target.join(name))
            .with_context(|| format!("could not copy '{}'", file.display()))?;
    }
    Ok(())
}

/// A project as opening it found it.
pub struct Opened {
    pub id: String,
    pub loro: LoroDoc,
    /// What the user should know although the project opened: a change lost
    /// to a crash, history that could not be tidied up.
    pub warnings: Vec<Error>,
    /// The snapshots the document holds, by file name.
    pub snapshots: Vec<String>,
    /// The newest heartbeat of each session found, by session: who may be
    /// here, before the first ones are read.
    pub heartbeats: Vec<(String, Heartbeat)>,
    pub consolidation: Option<Consolidation>,
}

impl Opened {
    /// A project with nothing in it yet.
    pub fn new(id: String) -> Self {
        Self {
            id,
            loro: LoroDoc::new(),
            warnings: Vec::new(),
            snapshots: Vec::new(),
            heartbeats: Vec::new(),
            consolidation: None,
        }
    }
}

/// The snapshot opening wrote of everything it read, and the files it
/// covers: every older snapshot, and every segment no session will append to
/// again - its session wrote a newer one, or is gone. Those are deleted once
/// every live session holds the snapshot.
pub struct Consolidation {
    pub snapshot: String,
    pub covers: Vec<PathBuf>,
}

/// Reads the project in `folder` into a new document, and consolidates it
/// when there is something to fold.
pub fn open(folder: &Path) -> Result<Opened> {
    let not_a_project = || {
        user_error!("'{}' is not a Coollab project", folder.display())
            .fix(format!("open a folder holding a {MANIFEST} file"))
    };
    let manifest: Manifest =
        persistence::read_versioned(&folder.join(MANIFEST), MANIFEST_MIGRATIONS)?
            .ok_or_else(not_a_project)?;
    if manifest.format > DOCUMENT_FORMAT {
        return Err(user_error!(
            "'{}' was saved by a newer Coollab: its format is {}, this one reads up to {DOCUMENT_FORMAT}",
            folder.display(),
            manifest.format
        )
        .fix("open it with the newer Coollab it was made with"));
    }

    let loro = LoroDoc::new();
    let mut warnings = Vec::new();
    let snapshots: Vec<PathBuf> = utils::dir_entries(&snapshots_folder(folder))?
        .into_iter()
        .filter(|file| is_snapshot(file))
        .collect();
    for snapshot in &snapshots {
        let bytes = utils::read_file(snapshot)?.unwrap_or_default();
        loro.import(&bytes)
            .with_context(|| format!("'{}' is damaged", snapshot.display()))
            .fix("restore the project from a backup")?;
    }
    let sessions = utils::dir_entries(&sync_folder(folder))?;
    let mut heartbeats = Vec::new();
    let mut covers: Vec<PathBuf> = snapshots.clone();
    for session in &sessions {
        let heartbeat = newest_heartbeat(session);
        let mut segments: Vec<(u32, PathBuf)> = utils::dir_entries(session)?
            .into_iter()
            .filter_map(|file| Some((segment_index(&file)?, file)))
            .collect();
        segments.sort();
        let is_live = heartbeat.as_ref().is_some_and(Heartbeat::is_fresh);
        // Only the newest segment of a session still there may grow.
        let closed = match is_live {
            true => segments.len().saturating_sub(1),
            false => segments.len(),
        };
        covers.extend(segments[..closed].iter().map(|(_, file)| file.clone()));
        if !is_live {
            covers.extend(
                utils::dir_entries(session)?
                    .into_iter()
                    .filter(|file| is_heartbeat(file)),
            );
        }
        if let (Some(heartbeat), Some(name)) = (heartbeat, session.file_name()) {
            heartbeats.push((name.to_string_lossy().into_owned(), heartbeat));
        }
        read_segments(&loro, segments.iter().map(|(_, file)| file), &mut warnings)?;
    }
    let mut held: Vec<String> = snapshots
        .iter()
        .map(|file| utils::display_filename(file))
        .collect();
    let folds_something = covers.iter().any(|file| !is_snapshot(file)) || snapshots.len() > 1;
    let consolidation = match folds_something {
        true => match write_snapshot(folder, &loro) {
            Ok(snapshot) => {
                held.push(snapshot.clone());
                Some(Consolidation { snapshot, covers })
            }
            Err(error) => {
                warnings.push(
                    error
                        .context("could not tidy up the project's history")
                        .fix("check the project's folder is writable"),
                );
                None
            }
        },
        false => None,
    };
    Ok(Opened {
        id: manifest.id,
        loro,
        warnings,
        snapshots: held,
        heartbeats,
        consolidation,
    })
}

/// The index of the segment at `path`; `None` for another file.
fn segment_index(path: &Path) -> Option<u32> {
    if !is_segment(path) {
        return None;
    }
    path.file_stem()?.to_str()?.parse().ok()
}

/// Writes a snapshot of everything `loro` holds, answering its name.
fn write_snapshot(folder: &Path, loro: &LoroDoc) -> Result<String> {
    let snapshot = loro
        .export(ExportMode::Snapshot)
        .internal_context("could not export the project")?;
    let name = snapshot_name(loro);
    utils::write_atomically(&snapshots_folder(folder).join(&name), &snapshot)?;
    Ok(name)
}

/// Merges the records of `segments` into `loro`. A torn last record is one
/// a crash cut short, which the user is told about.
fn read_segments<'a>(
    loro: &LoroDoc,
    segments: impl Iterator<Item = &'a PathBuf>,
    warnings: &mut Vec<Error>,
) -> Result<()> {
    for segment in segments {
        let records =
            persistence::read_records(segment).fix("restore the project from a backup")?;
        // At once: imported one by one, thousands of small records are slow.
        loro.import_batch(&records.records)
            .with_context(|| format!("'{}' is damaged", segment.display()))
            .fix("restore the project from a backup")?;
        if records.torn_tail {
            tracing::debug!("the last record of '{}' is torn", segment.display());
            warnings.push(
                user_error!(
                    "the last change before Coollab closed unexpectedly could not be recovered"
                )
                .fix("make that change again"),
            );
        }
    }
    Ok(())
}
