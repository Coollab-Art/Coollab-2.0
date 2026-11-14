use crate::editor_state::EditorState;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Coalesce, Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks,
    Trigger, UserCancel, Visibility, WhenUnwanted,
};
use utils::Result;

/// What saves one of the files the editor keeps between runs - a settings
/// file, the debug options - once armed. One write at a time, so an older
/// state can never land after a newer one, and the state as it is when the
/// save runs, so the last change is what gets saved. `max_delay` is how long
/// a change may wait to be written.
pub fn settings_saver(
    tasks: &Tasks,
    what: &'static str,
    path: PathBuf,
    max_delay: Duration,
    contents: fn(&EditorState) -> Result<Vec<u8>>,
) -> Trigger<SaveSettingsFile> {
    Trigger::new(
        tasks,
        Coalesce {
            settle: Duration::ZERO,
            min_interval: Duration::ZERO,
            max_delay,
        },
        move || SaveSettingsFile {
            what,
            path: path.clone(),
            contents,
        },
    )
}

/// One of the editor's own small files, written whole: settings, debug
/// options. Not the project, which has a storage of its own.
pub struct SaveSettingsFile {
    /// For the task's name and its errors: "user settings".
    what: &'static str,
    path: PathBuf,
    /// Reads, on the UI thread, what the file holds now.
    contents: fn(&EditorState) -> Result<Vec<u8>>,
}

// By hand: the monitor shows what is saved and where, not a function pointer.
impl std::fmt::Debug for SaveSettingsFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SaveSettingsFile")
            .field("what", &self.what)
            .field("path", &self.path)
            .finish()
    }
}

impl Task for SaveSettingsFile {
    type Output = ();

    fn name(&self) -> String {
        format!("Save the {}", self.what)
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

    /// The trigger's `max_delay` is the deadline.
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

    /// A change made right before quitting must not be lost.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Finish
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: format!(
                "It saves the {} just changed: cancelled, the change would be lost at the next start",
                self.what
            ),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let contents = self.contents;
        let saved = match task
            .main(move |editor: &mut EditorState| contents(editor))
            .await?
        {
            Ok(bytes) => {
                let path = self.path.clone();
                task.blocking(move || persistence::write(&path, &bytes))
                    .await?
            }
            Err(error) => Err(error),
        };
        // Reported from here rather than returned: nobody awaits a trigger's
        // task.
        if let Err(error) = saved {
            let error = error
                .context(format!("could not save the {}", self.what))
                .fix("check the folder it goes in is writable");
            task.main(|editor: &mut EditorState| editor.errors.report(error, None))
                .await?;
        }
        Ok(())
    }
}
