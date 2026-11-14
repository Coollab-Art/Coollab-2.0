use crate::{Family, TaskContext};
use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use std::future::Future;
use std::time::Duration;
use utils::Result;

/// Where work runs. A task's `run` future is polled on its [`Task::lane`];
/// its slices go to the lane named by the [`TaskContext`] method that made
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lane {
    /// Polled by the app's main thread each frame, which also hands it the
    /// resource `TaskContext::main` slices receive. Where results are applied.
    Main,
    /// Polled by the thread that owns the GPU queue, after the live frame,
    /// one slice at a time with a cap on how many are in flight. Its resource
    /// is what `TaskContext::gpu` slices receive.
    Gpu,
    /// A pool of worker threads, for computation.
    Cpu,
    /// A small pool for work that waits on the OS: files, the network.
    Blocking,
}

impl Lane {
    pub const ALL: [Lane; 4] = [Lane::Main, Lane::Gpu, Lane::Cpu, Lane::Blocking];

    /// Its position in [`Lane::ALL`].
    pub fn index(self) -> usize {
        match self {
            Lane::Main => 0,
            Lane::Gpu => 1,
            Lane::Cpu => 2,
            Lane::Blocking => 3,
        }
    }
}

/// What happens to the task once nothing wants it any more. A task's
/// interests are its handles (the spawner's and every `Dedup` joiner's) and
/// its parent; a `Cancel` task is cancelled when the last is withdrawn, a
/// `Continue` one is an interest of its own (`192-Task System.md`). A parent
/// that ends withdraws its interest from its children rather than cancelling
/// them. Separate from [`OnQuit`]:
/// "the awaiter left" and "the app is closing" are different questions with
/// different answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhenUnwanted {
    /// Nobody wants the answer any more, so the work stops: a screenshot a
    /// client stopped waiting for.
    Cancel,
    /// The work goes on without anyone awaiting it: an export the user can
    /// see in the UI, whose client disconnected. Only a force cancel ends it.
    Continue,
}

/// Whether the user, or a client, may cancel the task: the monitor's Cancel
/// button, the progress strip's, `tasks.cancel`. The app itself always may -
/// quitting, a shutdown - so this is about what the task is for, not
/// about whether it can stop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserCancel {
    Allowed,
    /// Part of the app working at all: cancelling it would only break
    /// something silently, like hot-reload.
    Refused {
        /// What the task does and what cancelling it would break, shown to
        /// whoever finds Cancel unavailable: "It loads the library files:
        /// cancelled, the nodes menu would offer nothing from the library".
        why: String,
    },
}

/// Whether the user sees the task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Visibility {
    /// A progress bar, a cancel button, a toast when done.
    ProgressBar,
    /// Only the debug monitor shows it.
    Invisible,
}

/// What Perform mode does to the task. Perform is for the live show, so
/// nothing competes with the live output there - not even for memory, which
/// is why nothing is ever paused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InPerform {
    /// Cannot start while in Perform, and entering Perform asks to cancel it
    /// or to stay out: an export.
    Refuse,
    /// Stays queued while in Perform if it never ran; one that started (polled
    /// once, even if queued again since) is cancelled on entering, since
    /// holding it would keep its memory.
    /// Derived, keyed work the consumer asks for again: thumbnails, warm-up.
    Hold,
    /// Runs regardless: the preview's compile, a command's answer, autosave.
    Continue,
}

/// What closing the app does to the task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OnQuit {
    /// Stopped silently.
    Cancel,
    /// The user is asked, with what closing now would lose.
    Ask { what_is_lost: String },
    /// Awaited before the app exits, within a time limit: the final save.
    Finish,
}

/// What spawning a task whose key is already live does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyPolicy {
    /// The newer input wins: the live task is cancelled and this one takes
    /// its place. The preview's compile.
    Supersede,
    /// The same work is already in flight: the live task is returned, this
    /// one is dropped. A thumbnail two widgets ask for.
    Dedup,
}

/// Identifies "the same work" across spawns. Built by the task, unique within
/// the app: `"preview_compile"`, `"thumbnail/<node>/<hash>"`. Together with
/// the output type: a spawn with the same key but another output type is a
/// task of its own, neither joined by `Dedup` nor cancelled by `Supersede`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskKey(pub String);

/// One type of background work: its policy in required methods, its work in
/// [`Task::run`]. One type per task, like a command: its arguments are its
/// fields, and its `Debug` is what the monitor shows about an instance.
///
/// Every policy method is required and has no default, so a new task cannot
/// forget a property, and the policy is attached to the type rather than
/// repeated at each spawn. The policy is read once, when the task is spawned.
/// `kind` is the one default: a label for statistics, which schedules
/// nothing.
pub trait Task: Debug + Send + 'static {
    /// Awaiting it, or reading it with `TaskHandle::try_end`, clones it, since
    /// several handles may share one task ([`KeyPolicy::Dedup`]). An output
    /// that is big, or not `Clone`, is moved out with
    /// `TaskHandle::try_take_end` by the one handle that wants it.
    type Output: Send + 'static;

    /// Shown to the user and in the monitor: "Export out.mp4".
    fn name(&self) -> String;
    /// What statistics and timing scopes group it by: the same for every
    /// task doing one kind of work, and never what the user named (a path, a
    /// file). Its type, unless one type runs varied work, which then names
    /// the work (a runtime job, its op's kind) - see `guidelines/tasks.md`.
    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }
    fn family(&self) -> Family;
    /// Where `run` is polled. Heavy work belongs in slices, not here: a
    /// `Main`-lane body runs on the UI thread.
    fn lane(&self) -> Lane;
    /// Counted from when the task is ready to run. Once due, the task runs
    /// ahead of every family, and so do its slices and child tasks, which
    /// are due when it is. Soft: it waits for a free thread like any other,
    /// and the registry counts how late it ran.
    fn deadline(&self) -> Option<Duration>;
    fn when_unwanted(&self) -> WhenUnwanted;
    fn visibility(&self) -> Visibility;
    fn in_perform(&self) -> InPerform;
    fn on_app_quit(&self) -> OnQuit;
    fn user_cancel(&self) -> UserCancel;
    fn key(&self) -> Option<(TaskKey, KeyPolicy)>;

    /// The work. `Send` so it can run on any lane; `impl Future` rather than
    /// `async fn` so that bound can be stated.
    fn run(self, task: TaskContext) -> impl Future<Output = Result<Self::Output>> + Send;
}
