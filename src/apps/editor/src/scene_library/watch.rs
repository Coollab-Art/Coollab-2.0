//! Keeping the library in step with its files once the editor runs: the
//! reload `watching` runs whenever they change.

use super::{NodeFileChange, read_node_file_changes, watch_node_folders};
use crate::editor_state::EditorState;
use crate::watching::keep_watching;
use coollab_scenes::Library;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks, UserCancel,
    Visibility, WhenUnwanted,
};
use utils::{Result, foldwatch};

/// Keeps the library in step with its files: a reload once their changes
/// have settled, and the poll that catches what the native watcher misses
/// (`watching`).
pub fn watch_node_files(
    tasks: &Tasks,
    watcher: &Arc<foldwatch::Watcher>,
    roots: BTreeMap<Library, PathBuf>,
) -> Result<()> {
    // The first batch, every file already there, is the library's load.
    keep_watching(tasks, watcher, "the library files", move |watcher| {
        ReloadNodeFiles {
            watcher,
            roots: roots.clone(),
        }
    })
}

/// Starts watching the node folder, which loads the library: the watcher
/// is built on the Blocking lane - it walks the whole folder - and handed to
/// the editor on the Main lane, which loads its first batch like any later
/// change. The editor starts with an empty library, so its window is up
/// before any file is read.
#[derive(Debug)]
pub struct StartWatchingNodeFiles {
    pub roots: BTreeMap<Library, PathBuf>,
}

impl Task for StartWatchingNodeFiles {
    type Output = ();

    fn name(&self) -> String {
        "Load the library files".to_owned()
    }

    /// The node menu is empty until it is done.
    fn family(&self) -> Family {
        Family::Visible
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
            why: "It loads the library files: cancelled, the nodes menu would offer nothing from the library".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let roots = self.roots;
        let watched = task.blocking(move || watch_node_folders(&roots)).await?;
        task.main(|editor: &mut EditorState| match watched {
            Ok(watcher) => editor.watch_node_files(watcher),
            // Where the user looks: with no library files, the nodes menu
            // offers nothing from the library.
            // Reported here, where the fix is known; the task then ends `Ok`,
            // so it is not reported a second time as a failure nobody read.
            Err(error) => {
                editor.errors.report(
                    error.fix("check the node folder exists and is readable, then restart"),
                    None,
                );
                Ok(())
            }
        })
        .await?
    }
}

/// Picks up what changed in the library files, once the changes have settled: the files are read and parsed on
/// the Blocking lane, and only the result is applied on the Main lane, where
/// the library and the document are.
struct ReloadNodeFiles {
    watcher: Weak<foldwatch::Watcher>,
    roots: BTreeMap<Library, PathBuf>,
}

impl std::fmt::Debug for ReloadNodeFiles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ReloadNodeFiles")
    }
}

impl Task for ReloadNodeFiles {
    type Output = ();

    fn name(&self) -> String {
        "Reload the library files".to_owned()
    }

    /// The edited node is likely on screen; the trigger's deadline promotes
    /// it anyway.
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
            why: "It applies the library files just edited: cancelled, those edits would not show until the next one".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let Self { watcher, roots } = self;
        // Gone with the editor: nothing left to reload for.
        let Some(watcher) = watcher.upgrade() else {
            return Ok(());
        };
        let (changes, watch_failure): (Vec<NodeFileChange>, _) = task
            .blocking(move || read_node_file_changes(&watcher, &roots))
            .await?;
        task.main(|editor: &mut EditorState| editor.apply_node_file_changes(changes, watch_failure))
            .await
    }
}
