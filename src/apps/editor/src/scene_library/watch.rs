//! Keeping the library in step with its files once the editor runs: the
//! reload `watching` runs whenever they change.

use super::{read_library_file_changes, watch_library_folders};
use crate::editor_state::EditorState;
use crate::watching::keep_watching;
use slots::Package;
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
/// (`watching`): each batch read and applied as the library's load is
/// ([`read_and_apply`]).
pub fn keep_watching_library_files(
    tasks: &Tasks,
    watcher: &Arc<foldwatch::Watcher>,
    roots: BTreeMap<Package, PathBuf>,
) -> Result<()> {
    keep_watching(tasks, watcher, "the library files", move |watcher| {
        ReloadLibraryFiles {
            watcher,
            roots: roots.clone(),
        }
    })
}

/// Starts watching the library folders, which loads the library: the watcher
/// is built on the Blocking lane - it walks every folder - its first batch,
/// every file there, read there too, and both handed to the editor on the
/// Main lane, which loads the batch as the library's load
/// ([`read_and_apply`]) before keeping up with later changes. The editor
/// starts with an empty library, so its window is up before any file is read.
#[derive(Debug)]
pub struct StartWatchingLibraryFiles {
    pub roots: BTreeMap<Package, PathBuf>,
}

impl Task for StartWatchingLibraryFiles {
    type Output = ();

    fn name(&self) -> String {
        "Load the library files".to_owned()
    }

    /// The nodes menu is empty until it is done.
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
        let watched = task
            .blocking({
                let roots = roots.clone();
                move || watch_library_folders(&roots)
            })
            .await?;
        let watcher = match watched {
            Ok(watcher) => Arc::new(watcher),
            // Where the user looks: with no library files, the nodes menu
            // offers nothing from the library.
            // Reported here, where the fix is known; the task then ends `Ok`,
            // so it is not reported a second time as a failure nobody read.
            Err(error) => {
                return task
                    .main(|editor: &mut EditorState| {
                        editor.errors.report(
                            error.fix(
                                "check the library folder exists and is readable, then restart",
                            ),
                            None,
                        );
                    })
                    .await;
            }
        };
        // Its first batch, every file there: an entry a project's copy came from is new to
        // the library, so no copy was current with it, and what differs is offered, never hot
        // reloaded - the project may have opened first.
        read_and_apply(&task, Arc::clone(&watcher), roots).await?;
        task.main(|editor: &mut EditorState| editor.watch_library_files(watcher))
            .await?
    }
}

/// Reads the library files `watcher` reported changed - on the Blocking lane, against a
/// snapshot of what the entries read import from, and who imports it - and applies them on the
/// Main lane (`EditorState::apply_library_reload`).
async fn read_and_apply(
    task: &TaskContext,
    watcher: Arc<foldwatch::Watcher>,
    roots: BTreeMap<Package, PathBuf>,
) -> Result<()> {
    let (modules, imports) = task
        .main(|editor: &mut EditorState| editor.library_imports())
        .await?;
    let (changes, watch_failure) = task
        .blocking(move || read_library_file_changes(&watcher, &roots, &modules, &imports))
        .await?;
    task.main(|editor: &mut EditorState| editor.apply_library_reload(changes, watch_failure))
        .await
}

/// Picks up what changed in the library files, once the changes have
/// settled: the files are read and parsed on the Blocking lane, and only the
/// result is applied on the Main lane, where the library and the document
/// are.
struct ReloadLibraryFiles {
    watcher: Weak<foldwatch::Watcher>,
    roots: BTreeMap<Package, PathBuf>,
}

impl std::fmt::Debug for ReloadLibraryFiles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ReloadLibraryFiles")
    }
}

impl Task for ReloadLibraryFiles {
    type Output = ();

    fn name(&self) -> String {
        "Reload the library files".to_owned()
    }

    /// The edited scene is likely on screen; the trigger's deadline promotes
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
        read_and_apply(&task, watcher, roots).await
    }
}
