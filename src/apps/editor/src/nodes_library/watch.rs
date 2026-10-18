//! Keeping the library in step with its files once the editor runs: the
//! reload a trigger fires on the watcher's native events, and the poll that
//! catches what the native watcher misses.

use super::{NodeFileChange, read_node_file_changes, watch_node_folder};
use crate::editor_state::EditorState;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tasks::{
    Coalesce, Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks,
    Trigger, UserCancel, Visibility, WhenUnwanted,
};
use utils::{Result, foldwatch};

/// Keeps the library in step with its files: a reload once their changes
/// have settled, armed by the watcher's native events (the trigger lives in
/// the watcher's callback), and a poll every few seconds for the changes the
/// native watcher misses (`192-Task System.md`).
pub fn watch_node_files(
    tasks: &Tasks,
    watcher: &Arc<foldwatch::Watcher>,
    nodes_root: PathBuf,
) -> Result<()> {
    let reload = Trigger::new(
        tasks,
        Coalesce {
            // Long enough for an editor to finish writing the file.
            settle: Duration::from_millis(100),
            // The recompile it causes is already keyed to supersede.
            min_interval: Duration::ZERO,
            max_delay: Duration::from_millis(500),
        },
        {
            // Weak: the watcher's callback holds this trigger, so a strong
            // one would keep the watcher alive forever.
            let watcher = Arc::downgrade(watcher);
            move || ReloadNodeFiles {
                watcher: watcher.clone(),
                nodes_root: nodes_root.clone(),
            }
        },
    );
    watcher.set_on_change({
        let reload = reload.clone();
        // Refused only at shutdown, when there is nothing to reload for.
        move || {
            let _ = reload.arm();
        }
    });
    // The first batch, every file already there, is the library's load.
    reload.force()?;
    // `WhenUnwanted::Continue`: dropping the handle leaves it running.
    tasks.spawn(PollNodeFiles {
        watcher: watcher.clone(),
    })?;
    Ok(())
}

/// Starts watching the node folder, which loads the library: the watcher
/// is built on the Blocking lane - it walks the whole folder - and handed to
/// the editor on the Main lane, which loads its first batch like any later
/// change. The editor starts with the builtin nodes only, so its window is
/// up before any file is read.
#[derive(Debug)]
pub struct StartWatchingNodeFiles {
    pub nodes_root: PathBuf,
}

impl Task for StartWatchingNodeFiles {
    type Output = ();

    fn name(&self) -> String {
        "Load the node files".to_owned()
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
            why: "It loads the node files: cancelled, the node menu would offer only the builtin nodes".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let nodes_root = self.nodes_root;
        let watched = task
            .blocking(move || watch_node_folder(&nodes_root))
            .await?;
        task.main(|editor: &mut EditorState| match watched {
            Ok(watcher) => editor.watch_node_files(watcher),
            // Where the user looks: with no node files, the node menu
            // offers only the builtins.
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

/// Picks up what changed in the node files. Spawned by the editor's
/// trigger once the changes have settled: the files are read and parsed on
/// the Blocking lane, and only the result is applied on the Main lane, where
/// the library and the document are.
struct ReloadNodeFiles {
    watcher: Weak<foldwatch::Watcher>,
    nodes_root: PathBuf,
}

impl std::fmt::Debug for ReloadNodeFiles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ReloadNodeFiles")
    }
}

impl Task for ReloadNodeFiles {
    type Output = ();

    fn name(&self) -> String {
        "Reload the node files".to_owned()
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
            why: "It applies the node files just edited: cancelled, those edits would not show until the next one".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let Self {
            watcher,
            nodes_root,
        } = self;
        // Gone with the editor: nothing left to reload for.
        let Some(watcher) = watcher.upgrade() else {
            return Ok(());
        };
        let changes: Vec<NodeFileChange> = task
            .blocking(move || read_node_file_changes(&watcher, &nodes_root))
            .await?;
        if changes.is_empty() {
            return Ok(());
        }
        task.main(|editor: &mut EditorState| editor.apply_node_file_changes(changes))
            .await
    }
}

/// Scans the node files every few seconds for the changes the native
/// watcher missed - on a network drive, or when a buffer overflows on
/// Windows. A change found arms the
/// reload like a native event does. Runs for as long as the editor
/// (`192-Task System.md`).
struct PollNodeFiles {
    watcher: Arc<foldwatch::Watcher>,
}

impl std::fmt::Debug for PollNodeFiles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PollNodeFiles")
    }
}

impl Task for PollNodeFiles {
    type Output = ();

    fn name(&self) -> String {
        "Watch the node files".to_owned()
    }

    fn family(&self) -> Family {
        Family::Background
    }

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

    /// A scan of a folder tree on a Blocking worker competes with nothing.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It catches the node file edits the system's watcher misses: cancelled, those would silently stop reloading".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        const INTERVAL: Duration = Duration::from_secs(5);
        loop {
            let watcher = self.watcher.clone();
            if let Err(error) = task.blocking(move || watcher.poll()).await? {
                task.main(|editor: &mut EditorState| {
                    editor.errors.report(
                        utils::Error::from(error)
                            .context("the node files could not be checked for changes")
                            .fix("edits to node files may not show until a restart"),
                        None,
                    )
                })
                .await?;
            }
            task.sleep(INTERVAL).await;
        }
    }
}
