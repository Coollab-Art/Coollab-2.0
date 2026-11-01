//! The project the editor has open: the folder its document is saved in,
//! change by change, and switching to another one - new, opened, or this one
//! saved elsewhere. What the folder holds: `folder`. Why: `207-Project
//! Document and Sync.md`.

mod asset_files;
mod folder;
mod import;
mod origins;
mod save;
#[cfg(not(target_arch = "wasm32"))]
mod scene_package;
mod sessions;
mod shared_files;
mod switch;
#[cfg(not(target_arch = "wasm32"))]
mod sync_probe;

pub use asset_files::{CopyAssetFiles, files_to_copy};
pub use folder::{Consolidation, MANIFEST, Opened, session};
pub use import::{ImportMode, Imported, ImportedContent, PlaceAt};
#[cfg(not(target_arch = "wasm32"))]
pub use import::{find_candidates, import, large};
pub use origins::{
    Check, CheckProjectFiles, Found, FoundFile, Origins, StartWatchingProjectFiles, files_to_watch,
    gather,
};
pub use save::{SaveProject, UnsavedChanges};
#[cfg(not(target_arch = "wasm32"))]
pub use scene_package::{read_scene_package, write_scene_package};
pub use sessions::{
    DeleteCovered, GONE_AFTER, Heartbeat, ReadFromOthers, ReadSessions, SayGoodbye,
    StartWatchingSessions, WriteHeartbeats, now_unix_seconds,
};
pub use shared_files::{CLAIM_SETTLES_AFTER, CopyClaimed};
pub use switch::{SavingAs, Switch, SwitchProject};
#[cfg(not(target_arch = "wasm32"))]
pub use sync_probe::ProbeSync;

use crate::document::Document;
use loro::VersionVector;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasks::{Coalesce, Tasks, Trigger};
use utils::{OptionExt, Result, ResultExt};

/// The open project, and what saves it.
pub struct Projects {
    /// `None` until the first one has opened, at startup.
    pub current: Option<Project>,
    /// Where a new project goes until it is saved somewhere: the machine's,
    /// which is where the user did not choose to put anything.
    pub untitled_folder: PathBuf,
    pub saver: Trigger<SaveProject>,
    /// How long a session appends to one segment: [`SEGMENT_LIFETIME`],
    /// shortened by tests.
    segment_lifetime: Duration,
}

impl Projects {
    pub fn new(tasks: &Tasks, untitled_folder: PathBuf) -> Self {
        Self {
            current: None,
            untitled_folder,
            saver: Trigger::new(
                tasks,
                // Each change as soon as it is made: a record is small, and
                // what is not written is what a crash loses.
                Coalesce {
                    settle: Duration::ZERO,
                    min_interval: Duration::ZERO,
                    max_delay: Duration::ZERO,
                },
                || SaveProject,
            ),
            segment_lifetime: SEGMENT_LIFETIME,
        }
    }

    #[cfg(test)]
    pub fn set_segment_lifetime(&mut self, lifetime: Duration) {
        self.segment_lifetime = lifetime;
    }

    /// Has the changes `document` holds that the project's folder does not
    /// saved, if there are any. Once a frame.
    pub fn save_soon(&self, document: &Document) -> Result<()> {
        let unsaved = self
            .current
            .as_ref()
            .is_some_and(|project| document.loro().oplog_vv() != project.written);
        // A save in progress may not have them: it arms again the frame after.
        if unsaved && !self.saver.is_armed() {
            self.saver
                .arm()
                .internal_context("the project could not be scheduled for saving")?;
        }
        Ok(())
    }

    /// The changes `document` holds that the folder does not, counted as
    /// written from now on, and the segment they go in: a new one once the
    /// current one is older than [`SEGMENT_LIFETIME`].
    pub fn take_unsaved(&mut self, document: &Document) -> Result<Option<UnsavedChanges>> {
        let lifetime = self.segment_lifetime;
        let Some(project) = &mut self.current else {
            return Ok(None);
        };
        let Some((changes, version)) = document.changes_since(&project.written)? else {
            return Ok(None);
        };
        if project.segment_started.elapsed() > lifetime {
            project.segment_index += 1;
            project.segment_started = Instant::now();
        }
        Ok(Some(UnsavedChanges {
            segment: project.segment(),
            changes,
            written_before: std::mem::replace(&mut project.written, version),
        }))
    }

    /// The changes `take_unsaved` handed out did not reach `segment`: the
    /// next save writes them again, unless the project is another one by
    /// now.
    pub fn saving_failed(&mut self, segment: &Path, written_before: VersionVector) {
        if let Some(project) = &mut self.current
            && segment.starts_with(&project.folder)
        {
            project.written = written_before;
        }
    }

    /// Counts the changes of other sessions `document` holds as written:
    /// merged in from their segments, they are never this session's to
    /// write.
    pub fn others_merged(&mut self, document: &Document) {
        let Some(project) = &mut self.current else {
            return;
        };
        let own = document.loro().peer_id();
        for (peer, counter) in document.loro().oplog_vv().iter() {
            if *peer != own {
                project.written.insert(*peer, *counter);
            }
        }
    }

    pub fn prepare_save_as(&self, document: &Document) -> Result<SavingAs> {
        let project = self
            .current
            .as_ref()
            .internal_context("saving as while no project is open")?;
        let (snapshot, version) = document.snapshot()?;
        let snapshot_name = folder::snapshot_name(document.loro());
        Ok(SavingAs {
            from: project.folder.clone(),
            from_untitled: project.is_untitled,
            id: project.id.clone(),
            snapshot,
            snapshot_name,
            version,
        })
    }
}

/// How long a session appends to one segment: a sync client uploads a file
/// once it stops changing, so a new one this often is how long others may
/// wait for a change of ours - plus their sync's 10 to 30 seconds (measured
/// on Drive, `207-Project Document and Sync.md`).
const SEGMENT_LIFETIME: Duration = Duration::from_secs(30);

pub struct Project {
    folder: PathBuf,
    /// One of the machine's untitled projects: "Save as" moves it out.
    is_untitled: bool,
    id: String,
    /// This session's name in the folder.
    session: String,
    /// The segment this session appends to now, and when it started it.
    segment_index: u32,
    segment_started: Instant,
    /// What the folder holds of the document, so a save appends only what
    /// is new.
    written: VersionVector,
    /// What each other session last said, by session: its newest heartbeat.
    heard_from: BTreeMap<String, Heartbeat>,
    /// The snapshots the document holds, by file name: what this session's
    /// heartbeats acknowledge.
    held_snapshots: Vec<String>,
}

impl Project {
    /// The project in `folder`, which holds `document` up to `written`.
    pub fn new(
        folder: PathBuf,
        is_untitled: bool,
        id: String,
        document: &Document,
        written: VersionVector,
        held_snapshots: Vec<String>,
    ) -> Self {
        Self {
            folder,
            is_untitled,
            id,
            session: folder::session(document.loro()),
            segment_index: 0,
            segment_started: Instant::now(),
            written,
            heard_from: BTreeMap::new(),
            held_snapshots,
        }
    }

    /// The other session `session` said `heartbeat`; an older one than it
    /// said already is no news, one of the same second may hold more.
    pub fn heard_from(&mut self, session: String, heartbeat: Heartbeat) {
        if session == self.session {
            return;
        }
        let is_newer = self
            .heard_from
            .get(&session)
            .is_none_or(|known| known.written_at_unix_seconds <= heartbeat.written_at_unix_seconds);
        if is_newer {
            self.heard_from.insert(session, heartbeat);
        }
    }

    /// The other sessions still here at `now_unix_seconds`, each with how
    /// long ago it last said so, in seconds.
    pub fn live_sessions(&self, now_unix_seconds: u64) -> Vec<(&str, u64)> {
        self.heard_from
            .iter()
            .map(|(session, heartbeat)| {
                let ago = now_unix_seconds.saturating_sub(heartbeat.written_at_unix_seconds);
                (session.as_str(), ago)
            })
            .filter(|(_, ago)| *ago < GONE_AFTER.as_secs())
            .collect()
    }

    /// Whether every other session still here holds the snapshot `name`.
    pub fn all_hold(&self, name: &str) -> bool {
        self.heard_from
            .values()
            .filter(|heartbeat| heartbeat.is_fresh())
            .all(|heartbeat| heartbeat.snapshots.iter().any(|held| held == name))
    }

    pub fn held_snapshots(&self) -> &[String] {
        &self.held_snapshots
    }

    /// The document holds the snapshot `name` too.
    pub fn holds(&mut self, name: String) {
        if !self.held_snapshots.contains(&name) {
            self.held_snapshots.push(name);
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    fn segment(&self) -> PathBuf {
        folder::segment(&self.folder, &self.session, self.segment_index)
    }

    /// For the menu: the folder's name, or that it has none.
    pub fn name(&self) -> String {
        if self.is_untitled {
            return "Untitled".to_owned();
        }
        utils::display_filename(&self.folder)
    }
}

/// `path` is a project's folder, or the manifest in it - what the file
/// picker returns.
pub fn folder_of(path: &Path) -> PathBuf {
    match (path.file_name(), path.parent()) {
        (Some(name), Some(folder)) if name == MANIFEST => folder.to_owned(),
        _ => path.to_owned(),
    }
}
