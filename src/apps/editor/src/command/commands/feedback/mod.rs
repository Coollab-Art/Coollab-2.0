//! The `feedback.*` group: a bug report or feedback, for the user to send
//! from the dialog and for an agent to prepare and - once its user agrees -
//! send (`204-Error Reporting.md`).

pub(in crate::command) mod dismiss_crash;
pub(in crate::command) mod open;
pub(in crate::command) mod open_performance_report;
pub(in crate::command) mod preview;
pub(in crate::command) mod send;

pub use dismiss_crash::DismissCrash;
pub use open::Open;
pub use open_performance_report::OpenPerformanceReport;
pub use preview::Preview;
pub use send::Send;

use crate::command::{Availability, CommandContext};
use crate::feedback::{Draft, FeedbackKind, ReportParts, redacted};
use crate::project::copy_files;
use crate::random::random_id;
use utils::{OptionExt, Result};

/// What a report is assembled from, as the editor stands now.
fn report_parts(ctx: &CommandContext, draft: Draft) -> Result<ReportParts> {
    let project = match draft.kind == FeedbackKind::Bug && draft.attach_project {
        true => {
            let mut people: Vec<String> = ctx
                .document
                .people()
                .map(|person| person.name.clone())
                .collect();
            people.sort();
            people.dedup();
            let redacted = redacted(ctx.document.loro(), &people)?;
            // A project of its own: opening it is never mistaken for the user's.
            Some(copy_files(&redacted, random_id()?)?)
        }
        false => None,
    };
    let log = match (draft.kind, draft.crashed_session) {
        (FeedbackKind::Feedback, _) => None,
        (FeedbackKind::Bug, false) => ctx.log.map(|log| log.file.clone()),
        (FeedbackKind::Bug, true) => Some(
            ctx.log
                .and_then(|log| log.unanswered_crash.clone())
                .internal_context("a crash was reported without one, which availability refuses")?,
        ),
    };
    Ok(ReportParts {
        draft,
        project,
        log,
        performance_bundle: ctx.feedback.performance_bundle.clone(),
    })
}

/// A report needs something said, or an error it is about; a crashed
/// session's needs the crash.
fn draft_availability(ctx: &CommandContext, draft: &Draft) -> Availability {
    if draft.message.trim().is_empty() && draft.about.is_none() && !draft.crashed_session {
        return Availability::Unavailable {
            reason: "the message is empty: say what happened, or what you would like".to_owned(),
        };
    }
    if draft.crashed_session
        && ctx
            .log
            .and_then(|log| log.unanswered_crash.as_ref())
            .is_none()
    {
        return Availability::Unavailable {
            reason: "no crashed session is waiting to be reported".to_owned(),
        };
    }
    Availability::Available
}
