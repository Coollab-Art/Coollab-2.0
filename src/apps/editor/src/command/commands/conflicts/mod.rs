//! Settling what this session and another changed at once (the merge review,
//! `207-Project Document and Sync.md`): use the value the document did not
//! keep, or keep the one it did; for a cell of a Switcher both filled, move or
//! remove one of its clips, or keep both; for a clip left in no cell, move or
//! remove it.

pub(in crate::command) mod keep;
pub(in crate::command) mod list;
pub(in crate::command) mod settle_cell;
pub(in crate::command) mod settle_orphan;
pub(in crate::command) mod use_other;

pub use keep::Keep;
pub use list::List;
pub use settle_cell::SettleCell;
pub use settle_orphan::SettleOrphan;
pub use use_other::UseOther;

use crate::command::{Availability, CommandContext};
use crate::document::Conflict;
use crate::project::Session;
use std::collections::BTreeMap;
use utils::{OptionExt, Result};

/// What the open project's session has not settled yet, by id.
fn unsettled<'a>(ctx: &'a CommandContext) -> Option<&'a BTreeMap<u64, Conflict>> {
    Some(ctx.projects.current.as_ref()?.session().conflicts())
}

/// The open project's session, to settle one of its conflicts.
fn session<'a>(ctx: &'a mut CommandContext) -> Result<&'a mut Session> {
    Ok(ctx
        .projects
        .current
        .as_mut()
        .internal_context("settling a conflict while no project is open")?
        .session_mut())
}

/// Available only while the conflict `id` is not settled.
fn require_unsettled(ctx: &CommandContext, id: u64) -> Availability {
    if unsettled(ctx).is_some_and(|conflicts| conflicts.contains_key(&id)) {
        Availability::Available
    } else {
        Availability::unavailable(format!("conflict {id} is settled already"))
    }
}
