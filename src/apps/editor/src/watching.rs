//! Keeping up with files on disk, the one way the editor does it: a
//! `foldwatch::Watcher`'s native events arm a trigger that runs the caller's
//! task once the changes settle, and a poll every few seconds catches what
//! the native watcher misses - on a network drive, or when a buffer
//! overflows on Windows. The library and the project's files both watch this
//! way (`192-Task System.md`).

use crate::editor_state::EditorState;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tasks::{
    Coalesce, Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks,
    Trigger, UserCancel, Visibility, WhenUnwanted,
};
use utils::{Result, foldwatch};

/// Runs the task `on_change` makes whenever `watcher` reports changes, once
/// they have settled - and once now, for the files already there, which the
/// watcher reports first. Stops once `watcher` is dropped: the task is handed
/// the watcher weakly, to drain it if it is still there. `what` names the
/// files in what the user is told when they can't be watched.
pub fn keep_watching<T: Task<Output = ()>>(
    tasks: &Tasks,
    watcher: &Arc<foldwatch::Watcher>,
    what: &'static str,
    on_change: impl Fn(Weak<foldwatch::Watcher>) -> T + Send + Sync + 'static,
) -> Result<()> {
    let run = Trigger::new(
        tasks,
        Coalesce {
            // Long enough for an editor to finish writing the file.
            settle: Duration::from_millis(100),
            // What it causes - a recompile - is already keyed to supersede.
            min_interval: Duration::ZERO,
            max_delay: Duration::from_millis(500),
        },
        {
            // Weak: the watcher's callback holds this trigger, so a strong
            // one would keep the watcher alive forever.
            let watcher = Arc::downgrade(watcher);
            move || on_change(watcher.clone())
        },
    );
    watcher.set_on_change({
        let run = run.clone();
        // Refused only at shutdown, when there is nothing left to run for.
        move || {
            let _ = run.arm();
        }
    });
    run.force()?;
    // `WhenUnwanted::Continue`: dropping the handle leaves it running.
    tasks.spawn(PollFiles {
        watcher: Arc::downgrade(watcher),
        what,
    })?;
    Ok(())
}

/// Scans the watched files every few seconds for the changes the native
/// watcher missed. A change found arms the trigger like a native event does.
/// Ends once the watcher is dropped.
struct PollFiles {
    watcher: Weak<foldwatch::Watcher>,
    what: &'static str,
}

impl std::fmt::Debug for PollFiles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "PollFiles({})", self.what)
    }
}

impl Task for PollFiles {
    type Output = ();

    fn name(&self) -> String {
        format!("Watch {}", self.what)
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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

    /// A scan on a Blocking worker competes with nothing.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: format!(
                "It catches the changes to {} the system's watcher misses: cancelled, those would silently be missed",
                self.what
            ),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        const INTERVAL: Duration = Duration::from_secs(5);
        let what = self.what;
        loop {
            let Some(watcher) = self.watcher.upgrade() else {
                return Ok(());
            };
            if let Err(error) = task.blocking(move || watcher.poll()).await? {
                task.main(move |editor: &mut EditorState| {
                    editor.errors.report(
                        utils::Error::from(error)
                            .context(format!("{what} could not be checked for changes"))
                            .fix("changes to them may not show until a restart"),
                        None,
                    )
                })
                .await?;
            }
            task.sleep(INTERVAL).await;
        }
    }
}
