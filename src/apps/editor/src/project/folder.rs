//! What a project folder holds, read and written off the UI thread:
//!
//! - `project.coollab`, which says the folder is a project, written once;
//! - `.coollab/sync/<session>/0.segment`: each session's changes, one record
//!   per command (`persistence::append_record`);
//! - `.coollab/snapshots/<session>.loro`: the whole document as one session
//!   found it;
//! - `assets/<id>.<extension>`: the files the project stores, which its
//!   assets name (`208-Project Assets.md`).
//!
//! Opening merges every snapshot and every record - merging is idempotent, so
//! overlap is harmless - then folds them into one snapshot. See
//! `207-Project Document and Sync.md`.

use crate::document::ASSETS_FOLDER;
use loro::{ExportMode, LoroDoc};
use persistence::Migration;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

pub const MANIFEST: &str = "project.coollab";
const MANIFEST_MIGRATIONS: &[Migration] = &[];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Tells two projects apart, whatever their folders are called.
    pub id: String,
}

/// Where this session appends its changes.
pub fn segment(folder: &Path, session: &str) -> PathBuf {
    sync_folder(folder).join(session).join("0.segment")
}

fn sync_folder(folder: &Path) -> PathBuf {
    folder.join(".coollab").join("sync")
}

fn snapshots_folder(folder: &Path) -> PathBuf {
    folder.join(".coollab").join("snapshots")
}

/// The session's name in the folder: its Loro peer id, drawn at random for
/// each session.
pub fn session(loro: &LoroDoc) -> String {
    format!("{:016x}", loro.peer_id())
}

/// Makes `folder` a project holding `snapshot`, if any. Refuses a folder
/// that already holds anything: a project is never written over.
pub fn create(folder: &Path, manifest: &Manifest, snapshot: Option<&[u8]>) -> Result<()> {
    if folder.exists() && utils::dir_has_entries(folder)? {
        return Err(user_error!("'{}' is not empty", folder.display())
            .fix("choose a new folder, or an empty one"));
    }
    if let Some(snapshot) = snapshot {
        // First, so a folder holding a manifest always holds the document.
        persistence::write(&snapshots_folder(folder).join("saved-as.loro"), snapshot)?;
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
}

/// Reads the project in `folder` into a new document, then replaces what it
/// read with one snapshot of it.
pub fn open(folder: &Path) -> Result<Opened> {
    let not_a_project = || {
        user_error!("'{}' is not a Coollab project", folder.display())
            .fix(format!("open a folder holding a {MANIFEST} file"))
    };
    let manifest: Manifest =
        persistence::read_versioned(&folder.join(MANIFEST), MANIFEST_MIGRATIONS)?
            .ok_or_else(not_a_project)?;

    let loro = LoroDoc::new();
    let mut warnings = Vec::new();
    let snapshots = utils::dir_entries(&snapshots_folder(folder))?;
    for snapshot in &snapshots {
        let bytes = utils::read_file(snapshot)?.unwrap_or_default();
        loro.import(&bytes)
            .with_context(|| format!("'{}' is damaged", snapshot.display()))
            .fix("restore the project from a backup")?;
    }
    let sessions = utils::dir_entries(&sync_folder(folder))?;
    for segment in sessions
        .iter()
        .map(|session| utils::dir_entries(session))
        .collect::<Result<Vec<_>>>()?
        .iter()
        .flatten()
    {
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

    if let Err(error) = consolidate(folder, &loro, &snapshots, &sessions) {
        warnings.push(
            error
                .context("could not tidy up the project's history")
                .fix("check the project's folder is writable"),
        );
    }
    Ok(Opened {
        id: manifest.id,
        loro,
        warnings,
    })
}

/// Writes everything `loro` holds as one snapshot, then removes the
/// snapshots and the sessions' folders it was read from. Only once the
/// snapshot is written: a failure in between leaves both, which the next
/// opening merges.
// TODO(Multi-User) only what every session acknowledged, once peers write
// into the folder (`207-Project Document and Sync.md`).
fn consolidate(
    folder: &Path,
    loro: &LoroDoc,
    snapshots: &[PathBuf],
    sessions: &[PathBuf],
) -> Result<()> {
    let snapshot = loro
        .export(ExportMode::Snapshot)
        .internal_context("could not export the project")?;
    let path = snapshots_folder(folder).join(format!("{}.loro", session(loro)));
    persistence::write(&path, &snapshot)?;
    for old in snapshots.iter().filter(|old| **old != path).chain(sessions) {
        utils::remove_path(old)?;
    }
    Ok(())
}
