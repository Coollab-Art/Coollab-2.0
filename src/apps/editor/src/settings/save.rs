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
/// save runs, so the last change is what gets saved. `coalesce` says when, as
/// [`written_within`] for most.
pub fn editor_file_saver(
    tasks: &Tasks,
    what: &'static str,
    path: PathBuf,
    coalesce: Coalesce,
    contents: fn(&EditorState) -> Result<Vec<u8>>,
) -> Trigger<SaveEditorFile> {
    Trigger::new(tasks, coalesce, move || {
        SaveEditorFile::new(what, path.clone(), move |editor: &EditorState| {
            contents(editor).map(Some)
        })
    })
}

/// Written on the change itself, a change never waiting more than
/// `max_delay`.
pub fn written_within(max_delay: Duration) -> Coalesce {
    Coalesce {
        settle: Duration::ZERO,
        min_interval: Duration::ZERO,
        max_delay,
    }
}

/// One of the editor's own small files, written whole: settings, debug
/// options, what a user last saw of a project. Not the project, which has a
/// storage of its own.
pub struct SaveEditorFile {
    /// For the task's name and its errors: "user settings".
    what: &'static str,
    path: PathBuf,
    contents: Contents,
}

/// Reads, on the UI thread as the save runs, what the file holds: `None` to write nothing.
type Contents = Box<dyn FnOnce(&EditorState) -> Result<Option<Vec<u8>>> + Send>;

impl SaveEditorFile {
    /// Writes at `path` what `contents` gives.
    pub fn new(
        what: &'static str,
        path: PathBuf,
        contents: impl FnOnce(&EditorState) -> Result<Option<Vec<u8>>> + Send + 'static,
    ) -> Self {
        Self {
            what,
            path,
            contents: Box::new(contents),
        }
    }
}

// By hand: the monitor shows what is saved and where, not a closure.
impl std::fmt::Debug for SaveEditorFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SaveEditorFile")
            .field("what", &self.what)
            .field("path", &self.path)
            .finish()
    }
}

impl Task for SaveEditorFile {
    type Output = ();

    fn name(&self) -> String {
        format!("Save the {}", self.what)
    }

    fn family(&self) -> Family {
        Family::Background
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    /// The trigger's `Coalesce::max_delay` is the deadline.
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
        let Self {
            what,
            path,
            contents,
        } = self;
        let saved = match task
            .main(move |editor: &mut EditorState| contents(editor))
            .await?
        {
            Ok(Some(bytes)) => {
                task.blocking(move || persistence::write(&path, &bytes))
                    .await?
            }
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        // Reported from here rather than returned: nobody awaits a trigger's
        // task.
        if let Err(error) = saved {
            let error = error
                .context(format!("could not save the {what}"))
                .fix("check the folder it goes in is writable");
            task.main(|editor: &mut EditorState| editor.errors.report(error, None))
                .await?;
        }
        Ok(())
    }
}
