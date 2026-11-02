use crate::editor_state::EditorState;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Appends this session's changes the project's folder does not hold yet,
/// as one record. One run at a time, so records land in the order the changes were
/// made.
#[derive(Debug)]
pub struct SaveProject;

/// What one run writes.
pub struct UnsavedChanges {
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
        let (segment, changes) = (unsaved.segment.clone(), unsaved.changes);
        let written = task
            .blocking(move || persistence::append_record(&segment, &changes))
            .await?;
        // Reported from here rather than returned: nobody awaits a trigger's
        // task.
        if let Err(error) = written {
            let error = error
                .context("could not save the project")
                .fix("check the project's folder is writable");
            task.main(move |editor: &mut EditorState| {
                editor.saving_failed(&unsaved.segment, unsaved.written_before);
                editor.errors.report(error, None);
            })
            .await?;
        }
        Ok(())
    }
}
