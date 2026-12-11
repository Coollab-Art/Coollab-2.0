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
pub fn settings_saver(
    tasks: &Tasks,
    what: &'static str,
    path: PathBuf,
    coalesce: Coalesce,
    contents: fn(&EditorState) -> Result<Vec<u8>>,
) -> Trigger<SaveSettingsFile> {
<<<<<<< Updated upstream
    Trigger::new(
        tasks,
        Coalesce {
            settle: Duration::ZERO,
            min_interval: Duration::ZERO,
            max_delay,
        },
        move || SaveSettingsFile {
            what,
            file: SettingsFile::At {
                path: path.clone(),
                contents,
            },
        },
    )
=======
    Trigger::new(tasks, coalesce, move || SaveSettingsFile {
        what,
        path: path.clone(),
        contents,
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
>>>>>>> Stashed changes
}

/// A [`settings_saver`] whose file `contents` chooses as the save runs - the open project's -
/// writing nothing when it answers `None`.
pub fn chosen_file_saver(
    tasks: &Tasks,
    what: &'static str,
    coalesce: Coalesce,
    contents: ChosenContents,
) -> Trigger<SaveSettingsFile> {
    Trigger::new(tasks, coalesce, move || SaveSettingsFile {
        what,
        file: SettingsFile::Chosen(contents),
    })
}

/// Reads, on the UI thread, the file to write and what it holds: `None` when there is none.
pub type ChosenContents = fn(&EditorState) -> Result<Option<(PathBuf, Vec<u8>)>>;

/// One of the editor's own small files, written whole: settings, debug
/// options, what a user last saw of a project. Not the project, which has a
/// storage of its own.
pub struct SaveSettingsFile {
    /// For the task's name and its errors: "user settings".
    what: &'static str,
    file: SettingsFile,
}

impl SaveSettingsFile {
    /// Writes `bytes` at `path`, read already: what a file chosen at save time held before the
    /// choice moves on - the view of a project being closed.
    pub fn holding(what: &'static str, path: PathBuf, bytes: Vec<u8>) -> Self {
        Self {
            what,
            file: SettingsFile::Held { path, bytes },
        }
    }
}

/// Where a [`SaveSettingsFile`] writes, and what: each read on the UI thread as the save runs.
#[derive(Clone)]
enum SettingsFile {
    At {
        path: PathBuf,
        contents: fn(&EditorState) -> Result<Vec<u8>>,
    },
    Chosen(ChosenContents),
    Held {
        path: PathBuf,
        bytes: Vec<u8>,
    },
}

// By hand: the monitor shows what is saved and where, not a function pointer.
impl std::fmt::Debug for SaveSettingsFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = match &self.file {
            SettingsFile::At { path, .. } | SettingsFile::Held { path, .. } => Some(path),
            SettingsFile::Chosen(_) => None,
        };
        formatter
            .debug_struct("SaveSettingsFile")
            .field("what", &self.what)
            .field("path", &path)
            .finish()
    }
}

impl Task for SaveSettingsFile {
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
        let file = self.file.clone();
        let saved = match task
            .main(move |editor: &mut EditorState| match file {
                SettingsFile::At { path, contents } => {
                    contents(editor).map(|bytes| Some((path, bytes)))
                }
                SettingsFile::Chosen(contents) => contents(editor),
                SettingsFile::Held { path, bytes } => Ok(Some((path, bytes))),
            })
            .await?
        {
            Ok(Some((path, bytes))) => {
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
                .context(format!("could not save the {}", self.what))
                .fix("check the folder it goes in is writable");
            task.main(|editor: &mut EditorState| editor.errors.report(error, None))
                .await?;
        }
        Ok(())
    }
}
