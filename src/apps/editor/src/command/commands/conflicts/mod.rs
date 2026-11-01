//! Settling what this session and another changed at once (the merge review,
//! `207-Project Document and Sync.md`): use the value the document did not
//! keep, or keep the one it did.

pub(in crate::command) mod keep;
pub(in crate::command) mod list;
pub(in crate::command) mod use_other;

pub use keep::Keep;
pub use list::List;
pub use use_other::UseOther;

use crate::command::{Availability, CommandContext};

/// Available only while the conflict `id` is not settled.
fn require_unsettled(ctx: &CommandContext, id: u64) -> Availability {
    match ctx
        .document
        .conflicts()
        .iter()
        .any(|(found, _)| *found == id)
    {
        true => Availability::Available,
        false => Availability::Unavailable {
            reason: format!("conflict {id} is settled already"),
        },
    }
}
