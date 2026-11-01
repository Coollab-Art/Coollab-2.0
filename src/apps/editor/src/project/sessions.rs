//! The other sessions writing the open project: their segments, watched as
//! the library's files are (`watching`), merged into the document as they
//! arrive - a teammate's through a sync client, another window's at once.
//! See `207-Project Document and Sync.md`.

use super::folder;
use crate::editor_state::EditorState;
use std::path::PathBuf;
use std::sync::Weak;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, Result, ResultExt, foldwatch};

/// Builds the watcher of the segments of the project in `folder` - on the
/// Blocking lane, since it lists them - and hands it to the editor.
#[derive(Debug)]
pub struct StartWatchingSessions {
    pub folder: PathBuf,
    /// This session's name: its own segments are not merged back.
    pub session: String,
}

impl Task for StartWatchingSessions {
    type Output = ();

    fn name(&self) -> String {
        "Start watching the project's other sessions".to_owned()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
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

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It brings in the changes made in the project's other sessions: cancelled, they would not show until the project is opened again".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let Self { folder, session } = self;
        let watched = task
            .blocking({
                let sync = folder::sync_folder(&folder);
                move || {
                    std::fs::create_dir_all(&sync)
                        .with_context(|| format!("could not create '{}'", sync.display()))?;
                    foldwatch::Watcher::new([&sync], ["segment"])
                        .context("could not watch the project's other sessions")
                }
            })
            .await?;
        task.main(move |editor: &mut EditorState| match watched {
            Ok(watcher) => editor.watch_sessions(folder, session, watcher),
            Err(error) => editor.errors.report(
                error.fix("changes made elsewhere will show once the project is opened again"),
                None,
            ),
        })
        .await
    }
}

/// Reads the segments of other sessions the watcher reported changed, and
/// hands their records to the editor to merge: spawned once their changes
/// have settled (`watching`).
pub struct ReadSessions {
    pub watcher: Weak<foldwatch::Watcher>,
    pub session: String,
}

impl std::fmt::Debug for ReadSessions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ReadSessions")
    }
}

impl Task for ReadSessions {
    type Output = ();

    fn name(&self) -> String {
        "Bring in the project's changes made elsewhere".to_owned()
    }

    /// What it brings in likely changes what is on screen.
    fn family(&self) -> Family {
        Family::Visible
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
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

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It brings in changes made in the project's other sessions: cancelled, those would not show until the next ones".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        // Replaced by a watcher of another project: nothing left to read.
        let Some(watcher) = self.watcher.upgrade() else {
            return Ok(());
        };
        let session = self.session;
        let (records, failure) = task
            .blocking(move || read_others(&watcher, &session))
            .await?;
        task.main(move |editor: &mut EditorState| editor.merge_sessions(records, failure))
            .await
    }
}

/// The records of the segments of sessions other than `session` that changed,
/// and what could not be read. A record torn at a segment's end is one its
/// session is still writing: read on its next change.
fn read_others(watcher: &foldwatch::Watcher, session: &str) -> (Vec<Vec<u8>>, Option<Error>) {
    let (events, watch_errors) = watcher.take_events();
    let mut records = Vec::new();
    let mut errors = watch_errors;
    for (path, event) in events {
        if event == foldwatch::Event::Removed
            || folder::session_of_segment(&path).as_deref() == Some(session)
        {
            continue;
        }
        match persistence::read_records(&path) {
            Ok(read) => records.extend(read.records),
            Err(error) => errors.push(error),
        }
    }
    let failure =
        Error::merged("some changes made elsewhere could not be read", errors).map(|error| {
            error.fix(
                "they are read again on their next change, or when the project is opened again",
            )
        });
    (records, failure)
}
