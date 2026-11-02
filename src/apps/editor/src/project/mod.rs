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
mod session;
mod sessions;
mod shared_files;
mod switch;

pub use asset_files::{CopyAssetFiles, files_to_copy};
pub use folder::{MANIFEST, Opened, session};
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
pub use session::Session;
pub use sessions::{DeleteCovered, ReadFromOthers};
pub use shared_files::{CLAIM_SETTLES_AFTER, CopyClaimed, SettleClaim};
pub use switch::{SavingAs, Switch, SwitchProject};

#[cfg(test)]
pub(crate) use folder::{ProjectFile, read_document};
#[cfg(test)]
pub(crate) use sessions::{Heartbeat, write_heartbeat};

use crate::document::Document;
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
        }
    }

    /// The session of the project in `folder` named `name`, while it is the
    /// open one.
    pub fn session_mut(&mut self, folder: &Path, name: &str) -> Option<&mut Session> {
        self.current
            .as_mut()
            .filter(|project| project.folder == folder && project.session.name() == name)
            .map(Project::session_mut)
    }

    /// Has the changes of this session `document` holds that the project's
    /// folder does not saved, if there are any. Once a frame.
    pub fn save_soon(&self, document: &Document) -> Result<()> {
        let unsaved = self
            .current
            .as_ref()
            .is_some_and(|project| document.own_change_count() != project.written);
        // A save in progress may not have them: it arms again the frame after.
        if unsaved && !self.saver.is_armed() {
            self.saver
                .arm()
                .internal_context("the project could not be scheduled for saving")?;
        }
        Ok(())
    }

    /// This session's changes `document` holds that the folder does not,
    /// counted as written from now on, and the segment they go in: a new one
    /// once the current one is older than [`SEGMENT_LIFETIME`] at `now`. The
    /// others' changes are in their own segments: never this session's to
    /// write.
    pub fn take_unsaved(
        &mut self,
        document: &Document,
        now: Instant,
    ) -> Result<Option<UnsavedChanges>> {
        let Some(project) = &mut self.current else {
            return Ok(None);
        };
        let Some((changes, count)) = document.own_changes_since(project.written)? else {
            return Ok(None);
        };
        if now.duration_since(project.segment_started) > SEGMENT_LIFETIME {
            project.segment_index += 1;
            project.segment_started = now;
        }
        Ok(Some(UnsavedChanges {
            segment: project.segment(),
            changes,
            written_before: std::mem::replace(&mut project.written, count),
        }))
    }

    /// The changes `take_unsaved` handed out did not reach `segment`: the
    /// next save writes them again, unless the project is another one by
    /// now.
    pub fn saving_failed(&mut self, segment: &Path, written_before: i32) {
        if let Some(project) = &mut self.current
            && segment.starts_with(&project.folder)
        {
            project.written = written_before;
        }
    }

    pub fn prepare_save_as(&self, document: &Document) -> Result<SavingAs> {
        let project = self
            .current
            .as_ref()
            .internal_context("saving as while no project is open")?;
        Ok(SavingAs {
            from: project.folder.clone(),
            from_untitled: project.is_untitled,
            id: project.id.clone(),
            snapshot: folder::Snapshot::of(document.loro())?,
            written: document.own_change_count(),
        })
    }
}

/// How long a session appends to one segment: a sync client uploads a file
/// once it stops changing, so a new one this often is how long others may
/// wait for a change of ours - plus their sync's 10 to 30 seconds (measured
/// on Google Drive, `207-Project Document and Sync.md`).
const SEGMENT_LIFETIME: Duration = Duration::from_secs(30);

pub struct Project {
    folder: PathBuf,
    /// One of the machine's untitled projects: "Save as" moves it out.
    is_untitled: bool,
    id: String,
    session: Session,
    /// The segment this session appends to now, and when it started it.
    segment_index: u32,
    segment_started: Instant,
    /// How many of this session's changes the folder holds, so a save
    /// appends only what is new.
    written: i32,
}

impl Project {
    /// The project in `folder`, which holds `written` of this session's
    /// changes, as `session` sees it, from `now`.
    pub fn new(
        folder: PathBuf,
        is_untitled: bool,
        id: String,
        session: Session,
        written: i32,
        now: Instant,
    ) -> Self {
        Self {
            folder,
            is_untitled,
            id,
            session,
            segment_index: 0,
            segment_started: now,
            written,
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    /// Brings the session up to date with what the others said and who
    /// `document` says they are: the files a finished consolidation covers,
    /// to delete, if one did (`Session::update`).
    pub fn update_session(
        &mut self,
        tasks: &Tasks,
        document: &Document,
    ) -> Result<Option<Vec<PathBuf>>> {
        self.session.update(tasks, &self.folder, document)
    }

    /// Ends this session of the project (`Session::end`).
    pub fn end_session(&mut self, tasks: &Tasks) -> Result<()> {
        self.session.end(tasks, &self.folder)
    }

    fn segment(&self) -> PathBuf {
        folder::ProjectFile::Segment {
            session: self.session.name().to_owned(),
            index: self.segment_index,
        }
        .path(&self.folder)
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
