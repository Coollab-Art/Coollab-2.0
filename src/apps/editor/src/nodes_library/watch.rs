//! Keeping the library in step with its files once the editor runs: the
//! reload a trigger fires on the watcher's native events, and the poll that
//! catches what the native watcher misses.

use crate::editor_state::EditorState;
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Coalesce, Family, HandleDrop, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey,
    Tasks, Trigger, Visibility,
};
use utils::{Result, foldwatch};

/// Keeps the library in step with its files: a reload once their changes
/// have settled, armed by the watcher's native events (the trigger lives in
/// the watcher's callback), and a poll every few seconds for the changes the
/// native watcher misses (`192-Task System.md`).
pub fn watch_node_files(tasks: &Tasks, watcher: &Arc<foldwatch::Watcher>) -> Result<()> {
    let reload = Trigger::new(
        tasks,
        Coalesce {
            // Long enough for an editor to finish writing the file.
            settle: Duration::from_millis(100),
            // The recompile it causes is already keyed to supersede.
            min_interval: Duration::ZERO,
            max_delay: Duration::from_millis(500),
        },
        || ReloadNodeFiles,
    );
    watcher.set_on_change({
        let reload = reload.clone();
        // Refused only at shutdown, when there is nothing to reload for.
        move || {
            let _ = reload.arm();
        }
    });
    tasks
        .spawn(PollNodeFiles {
            watcher: watcher.clone(),
        })?
        .detach();
    Ok(())
}

/// Picks up what changed in the node files. Spawned by the editor's
/// trigger once the changes have settled; the reload itself runs on the
/// Main lane, where the library and the document are.
#[derive(Debug)]
struct ReloadNodeFiles;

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

    fn lane(&self) -> Lane {
        Lane::Main
    }

    /// The trigger's `max_delay` is the deadline.
    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn on_handle_drop(&self) -> HandleDrop {
        HandleDrop::Detach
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

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        task.main(|editor: &mut EditorState| editor.reload_node_files())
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

    fn on_handle_drop(&self) -> HandleDrop {
        HandleDrop::Detach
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

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        const INTERVAL: Duration = Duration::from_secs(5);
        loop {
            let watcher = self.watcher.clone();
            if let Err(error) = task.blocking(move || watcher.poll()).await? {
                tracing::error!("Node watcher poll failed: {error}");
            }
            task.sleep(INTERVAL).await;
        }
    }
}
