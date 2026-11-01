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
mod switch;
#[cfg(not(target_arch = "wasm32"))]
mod sync_probe;

pub use asset_files::{CopyAssetFiles, files_to_copy};
pub use folder::MANIFEST;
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
pub use switch::{SavingAs, Switch, SwitchProject};
#[cfg(not(target_arch = "wasm32"))]
pub use sync_probe::ProbeSync;

use crate::document::Document;
use loro::VersionVector;
use std::path::{Path, PathBuf};
use std::time::Duration;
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
    /// written from now on.
    pub fn take_unsaved(&mut self, document: &Document) -> Result<Option<UnsavedChanges>> {
        let Some(project) = &mut self.current else {
            return Ok(None);
        };
        let Some((changes, version)) = document.changes_since(&project.written)? else {
            return Ok(None);
        };
        Ok(Some(UnsavedChanges {
            segment: project.segment.clone(),
            changes,
            written_before: std::mem::replace(&mut project.written, version),
        }))
    }

    /// The changes `take_unsaved` handed out did not reach `segment`: the
    /// next save writes them again.
    pub fn saving_failed(&mut self, segment: &Path, written_before: VersionVector) {
        if let Some(project) = &mut self.current
            && project.segment == segment
        {
            project.written = written_before;
        }
    }

    pub fn prepare_save_as(&self, document: &Document) -> Result<SavingAs> {
        let project = self
            .current
            .as_ref()
            .internal_context("saving as while no project is open")?;
        let (snapshot, version) = document.snapshot()?;
        Ok(SavingAs {
            from: project.folder.clone(),
            from_untitled: project.is_untitled,
            id: project.id.clone(),
            snapshot,
            version,
        })
    }
}

pub struct Project {
    folder: PathBuf,
    /// One of the machine's untitled projects: "Save as" moves it out.
    is_untitled: bool,
    id: String,
    /// Where this session appends its changes.
    segment: PathBuf,
    /// What the folder holds of the document, so a save appends only what
    /// is new.
    written: VersionVector,
}

impl Project {
    /// The project in `folder`, which holds `document` up to `written`.
    pub fn new(
        folder: PathBuf,
        is_untitled: bool,
        id: String,
        document: &Document,
        written: VersionVector,
    ) -> Self {
        let segment = folder::segment(&folder, &folder::session(document.loro()));
        Self {
            folder,
            is_untitled,
            id,
            segment,
            written,
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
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
