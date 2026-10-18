//! A task's start and end in the log: a visible one at `info`, the rest at
//! `debug`, where `log.verbose` finds them.

use tasks::{TaskInfo, TaskState, Visibility};

pub fn log_task_event(info: &TaskInfo) {
    let what = match info.state {
        TaskState::Queued => "started",
        // Only the start and the end are reported.
        TaskState::Running | TaskState::Waiting => return,
        TaskState::Done => "done",
        TaskState::Failed => "failed",
        TaskState::Cancelled => "cancelled",
    };
    let error = info
        .error
        .as_ref()
        .map(|error| format!(": {error}"))
        .unwrap_or_default();
    match info.visibility {
        Visibility::ProgressBar => tracing::info!(
            target: "coollab::task",
            "task #{} '{}' {what}{error}", info.id.0, info.name
        ),
        Visibility::Invisible => tracing::debug!(
            target: "coollab::task",
            "task #{} '{}' {what}{error}", info.id.0, info.name
        ),
    }
}
