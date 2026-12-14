//! The project the editor has open: the folder its document is saved in,
//! change by change, and switching to another one - new, opened, or this one
//! saved elsewhere. What the folder holds: `folder`. Why:
//! `207-Project Document and Sync.md`.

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
mod view;

pub use asset_files::{AssetFileWrite, BringInAssetFiles, files_to_bring_in};
pub use folder::{
    MANIFEST, Manifest, Opened, ProjectFolderFiles, Snapshot, new_project_files, session,
};
pub use import::{ImportMode, ImportedAudio, ImportedContent, ImportedScene};
#[cfg(not(target_arch = "wasm32"))]
pub use import::{LargeFile, find_candidates, import, large, not_imported_warning};
pub use origins::{
    Check, CheckProjectFiles, Found, FoundFile, Origins, StartWatchingProjectFiles, files_to_watch,
    gather,
};
pub use save::{SaveProject, UnsavedChanges};
#[cfg(not(target_arch = "wasm32"))]
pub use scene_package::{read_scene_package, write_scene_package};
pub use session::Session;
pub use sessions::{DeleteCovered, ReadFromOthers};
pub use shared_files::copy_in;
pub use switch::{SavingAs, Switch, SwitchProject};
pub use view::{PreviewView, ProjectView, encode_view};

#[cfg(test)]
pub(crate) use folder::{DOCUMENT_FORMAT, ProjectFile, read_document};
#[cfg(test)]
pub(crate) use sessions::{Heartbeat, write_heartbeat};
#[cfg(test)]
pub(crate) use view::{Playback, read_view};

use crate::document::Document;
use crate::settings::SaveEditorFile;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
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
    /// Where what each user last saw of each project is kept (`view`): the machine's too.
    pub views_folder: PathBuf,
    pub saver: Trigger<SaveProject>,
}

impl Projects {
    pub fn new(tasks: &Tasks, untitled_folder: PathBuf, views_folder: PathBuf) -> Self {
        Self {
            current: None,
            untitled_folder,
            views_folder,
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

    /// The user changed what they see of the open project (`view`): it is saved soon.
    pub fn view_changed(&self) -> Result<()> {
        let Some(project) = &self.current else {
            return Ok(());
        };
        (project.view_saver.arm())
            .internal_context("the view of the project could not be scheduled for saving")
    }

    /// Whether a save of the open project's view is to come.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_saving_view(&self) -> bool {
        (self.current.as_ref()).is_some_and(|project| project.view_saver.is_armed())
    }

    /// The open project's view file, while the view saved there is its own: its folder created,
    /// so a new project left untouched leaves nothing behind, and not ended, the view then being
    /// the next project's.
    pub fn view_file_to_save(&self) -> Option<&Path> {
        self.current
            .as_ref()
            .filter(|project| project.folder_state == FolderState::Created && !project.ended)
            .map(|project| project.view_file.as_path())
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
        // A save that failed is tried again with the next change, not every
        // frame.
        let unsaved = self.current.as_ref().is_some_and(|project| {
            let count = document.own_change_count();
            let untouched = match project.folder_state {
                FolderState::Created => false,
                FolderState::NotCreatedYet { opened_with } => count == opened_with,
            };
            count != project.written && project.failed_at != Some(count) && !untouched
        });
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
        let create = match project.folder_state {
            FolderState::Created => None,
            FolderState::NotCreatedYet { .. } => Some(Manifest::new(project.id.clone())),
        };
        Ok(Some(UnsavedChanges {
            folder: project.folder.clone(),
            create,
            writes: project.writes.clone(),
            segment: project.segment(),
            changes,
            written_before: std::mem::replace(&mut project.written, count),
        }))
    }

    /// The changes `take_unsaved` handed out did not reach the project in
    /// `folder`: the next save writes them again. Whether that project is
    /// still the open one: one saved elsewhere since has them in its
    /// snapshot, and its failure concerns nobody.
    pub fn saving_failed(&mut self, folder: &Path, written_before: i32) -> bool {
        let Some(project) = self
            .current
            .as_mut()
            .filter(|project| project.folder == folder)
        else {
            return false;
        };
        project.failed_at = Some(project.written);
        project.written = written_before;
        true
    }

    /// The first save created the folder of the project in `folder`: its
    /// session starts. Whether that project is still the open one.
    pub fn created(&mut self, tasks: &Tasks, folder: &Path) -> Result<bool> {
        let Some(project) = self
            .current
            .as_mut()
            .filter(|project| project.folder == folder)
        else {
            return Ok(false);
        };
        project.folder_state = FolderState::Created;
        project.session.start(tasks, folder)?;
        Ok(true)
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
            writes: project.writes.clone(),
        })
    }
}

/// How long a session appends to one segment: a sync client uploads a file
/// once it stops changing, so a new one this often is how long others may
/// wait for a change of ours - plus their sync's 10 to 30 seconds (measured
/// on Google Drive, `207-Project Document and Sync.md`).
const SEGMENT_LIFETIME: Duration = Duration::from_secs(30);

/// Whether a project's folder is on disk yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderState {
    Created,
    /// A new project: its first change creates the folder, so one left
    /// untouched leaves nothing behind. What Coollab writes by itself as it
    /// opens a project is no change: `opened_with` counts this session's
    /// changes once it did.
    NotCreatedYet {
        opened_with: i32,
    },
}

pub struct Project {
    folder: PathBuf,
    folder_state: FolderState,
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
    /// How many of this session's changes there were when a save last
    /// failed: none is tried again until there is another.
    failed_at: Option<i32>,
    /// Held while a save appends to the folder, and while "Save as" removes
    /// an untitled one: a save never recreates a folder that is going away.
    writes: Arc<Mutex<()>>,
    /// Where what this user sees of it is saved (`view`).
    view_file: PathBuf,
    /// Writes its view, off the UI thread, once the user changed it.
    view_saver: Trigger<SaveEditorFile>,
    /// Its session ended, its view written: it is closing.
    ended: bool,
}

impl Project {
    /// The project in `folder`, which holds `written` of this session's
    /// changes, as `session` sees it, from `now`, its view saved under `views_folder`.
    #[expect(
        clippy::too_many_arguments,
        reason = "what a project is made of, each given by its caller"
    )]
    pub fn new(
        tasks: &Tasks,
        folder: PathBuf,
        folder_state: FolderState,
        is_untitled: bool,
        id: String,
        session: Session,
        written: i32,
        now: Instant,
        views_folder: &Path,
    ) -> Self {
        let view_file = view::view_file(views_folder, &id);
        Self {
            view_saver: view::view_saver(tasks, view_file.clone()),
            view_file,
            ended: false,
            folder,
            folder_state,
            is_untitled,
            id,
            session,
            segment_index: 0,
            segment_started: now,
            written,
            failed_at: None,
            writes: Arc::default(),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn id(&self) -> &str {
        &self.id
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

    /// Ends this session of the project (`Session::end`) and writes `view`, what the user sees of
    /// it now, whether it changed or not - a playing time is no change to save until then. Once:
    /// as the editor quits, or another project takes its place.
    pub fn end(&mut self, tasks: &Tasks, view: &ProjectView) -> Result<()> {
        if std::mem::replace(&mut self.ended, true) {
            return Ok(());
        }
        let saved = match self.folder_state {
            FolderState::Created => view::save_view_now(tasks, self.view_file.clone(), view)
                .internal_context("could not save where the preview was"),
            FolderState::NotCreatedYet { .. } => Ok(()),
        };
        self.session.end(tasks, &self.folder).and(saved)
    }

    fn segment(&self) -> PathBuf {
        folder::ProjectFile::Segment {
            session: self.session.name().to_owned(),
            index: self.segment_index,
        }
        .path(&self.folder)
    }

    /// For the menu: the folder's name - an untitled project's says when it
    /// was started.
    pub fn name(&self) -> String {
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
