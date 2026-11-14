use super::MANIFEST;
use super::folder::{self, Manifest};
use crate::editor_state::EditorState;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Result, user_error};

/// Appends this session's changes the project's folder does not hold yet,
/// as one record. One run at a time, so records land in the order the changes were
/// made.
#[derive(Debug)]
pub struct SaveProject;

/// What one run writes.
pub struct UnsavedChanges {
    /// The project's.
    pub folder: PathBuf,
    /// What makes `folder` a project first, when the project is not on disk
    /// yet: these are its first changes.
    pub create: Option<Manifest>,
    /// Held while appending, so the folder is not removed meanwhile
    /// (`Project::writes`).
    pub writes: Arc<Mutex<()>>,
    pub segment: PathBuf,
    pub changes: Vec<u8>,
    /// How many of this session's changes the folder held before, to go
    /// back to if writing fails.
    pub written_before: i32,
}

impl Task for SaveProject {
    type Output = ();

    fn name(&self) -> String {
        "Save the project".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    /// The last change before quitting must not be lost.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Finish
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It saves the change just made: cancelled, the change would be lost".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let unsaved = task
            .main(|editor: &mut EditorState| editor.take_unsaved_changes())
            .await??;
        let Some(unsaved) = unsaved else {
            return Ok(());
        };
        let UnsavedChanges {
            folder,
            create,
            writes,
            segment,
            changes,
            written_before,
        } = unsaved;
        let creates = create.is_some();
        let written = task
            .blocking({
                let folder = folder.clone();
                move || {
                    let _writing = utils::lock(&writes);
                    let Some(manifest) = create else {
                        // Never brought back to life by a save: one moved
                        // by "Save as" is saved where it went.
                        if !folder.join(MANIFEST).is_file() {
                            return Err(user_error!(
                                "the project's folder '{}' is gone",
                                folder.display()
                            ));
                        }
                        return persistence::append_record(&segment, &changes);
                    };
                    // The manifest last, so a folder holding one always
                    // holds the document.
                    persistence::append_record(&segment, &changes)?;
                    folder::write_manifest(&folder, &manifest)
                }
            })
            .await?;
        if creates && written.is_ok() {
            task.main(move |editor: &mut EditorState| editor.project_created(&folder))
                .await?;
            return Ok(());
        }
        // Reported from here rather than returned: nobody awaits a trigger's
        // task.
        if let Err(error) = written {
            let error = error.context("could not save the project").fix(
                "check the project's folder is there and writable, or save the project elsewhere",
            );
            task.main(move |editor: &mut EditorState| {
                editor.saving_failed(&folder, written_before, error)
            })
            .await?;
        }
        Ok(())
    }
}
