//! The `log.*` group: the session's log file, for an agent to read and a
//! user to find.

pub(in crate::command) mod read;
pub(in crate::command) mod reveal;

pub use read::Read;
pub use reveal::Reveal;

use crate::command::{Availability, CommandContext};
use crate::logging::LogSession;
use utils::{OptionExt, Result};

/// Available only when this editor writes a log file.
fn require_log(ctx: &CommandContext) -> Availability {
    match ctx.log {
        Some(_) => Availability::Available,
        None => Availability::Unavailable {
            reason: "this editor writes no log file (a test, or a browser)".to_owned(),
        },
    }
}

/// The session, which `require_log` already vouched for.
fn log_session<'a>(ctx: &CommandContext<'a>) -> Result<&'a LogSession> {
    ctx.log
        .internal_context("a log command ran without a log file, which its availability refuses")
}
