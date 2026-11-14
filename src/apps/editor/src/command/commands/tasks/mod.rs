//! The `tasks.*` group: the task system as a client sees it - every task
//! listed with its state and progress, what each kind took, and the actions
//! the debug monitor has. The scheduling itself is the `tasks` package's.

pub(in crate::command) mod cancel;
pub(in crate::command) mod get;
pub(in crate::command) mod list;
pub(in crate::command) mod pause;
pub(in crate::command) mod read_statistics;
pub(in crate::command) mod resume;
pub(in crate::command) mod set_family;
pub(in crate::command) mod start_dummy;

pub use cancel::Cancel;
pub use get::Get;
pub use list::List;
pub use pause::Pause;
pub use read_statistics::ReadStatistics;
pub use resume::Resume;
pub use set_family::SetFamily;
pub use start_dummy::StartDummy;

use crate::command::{Availability, CommandContext};
use tasks::TaskId;

/// Available only while the task is live: a finished one has nothing left
/// to cancel, pause or reprioritize.
fn require_live(ctx: &CommandContext, id: u64) -> Availability {
    match ctx.tasks.info(TaskId(id)) {
        Some(info) if !info.state.is_terminal() => Availability::Available,
        Some(info) => Availability::Unavailable {
            reason: format!("task #{id} has already finished ({:?})", info.state),
        },
        None => Availability::Unavailable {
            reason: no_such_task(id),
        },
    }
}

fn no_such_task(id: u64) -> String {
    format!("no task #{id} - `tasks.list` names every task")
}
