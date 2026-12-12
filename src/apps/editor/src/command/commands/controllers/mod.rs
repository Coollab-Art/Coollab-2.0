//! The project's controller mappings: mapping a control onto a UiNode's input,
//! removing a mapping, and editing what it does. Each is an edit of the
//! document, undone and synced like any other (`document::controller_mappings`).

pub(in crate::command) mod map;
pub(in crate::command) mod remove;
pub(in crate::command) mod set_action;
pub(in crate::command) mod set_range;
pub(in crate::command) mod set_takeover;

pub use map::Map;
pub use remove::Remove;
pub use set_action::SetAction;
pub use set_range::SetRange;
pub use set_takeover::SetTakeover;

use crate::command::{Availability, CommandContext};
use crate::document::{ControllerMapping, Edit, MappingId};
use control::Action;
use utils::{OptionExt, Result};

/// Available while the mapping `id` is in the project.
fn require_mapping(ctx: &CommandContext, id: MappingId) -> Availability {
    match ctx.document.controller_mapping(id) {
        Some(_) => Availability::Available,
        None => Availability::unavailable(format!("mapping {id} is no longer in the project")),
    }
}

/// Available while the mapping `id` is in the project and `action` can drive
/// the value it was learned for.
fn require_action_suits(ctx: &CommandContext, id: MappingId, action: &Action) -> Availability {
    let Some(mapping) = ctx.document.controller_mapping(id) else {
        return require_mapping(ctx, id);
    };
    match mapping.mapping.verify_action(action) {
        Ok(()) => Availability::Available,
        Err(error) => Availability::unavailable(error.to_string()),
    }
}

/// The action of the mapping `id`, which availability found.
fn action_of<'a>(ctx: &'a CommandContext, id: MappingId) -> Result<&'a Action> {
    Ok(&(ctx.document.controller_mapping(id))
        .with_internal_context(|| format!("mapping {id}, which availability found, is gone"))?
        .mapping
        .action)
}

/// Gives the mapping `id`, which availability found, the action `action`.
fn set_action(ctx: &mut CommandContext, id: MappingId, action: Action) -> Result<()> {
    let mut mapping: ControllerMapping = (ctx.document.controller_mapping(id))
        .with_internal_context(|| format!("mapping {id}, which availability found, is gone"))?
        .clone();
    mapping.mapping.action = action;
    ctx.apply(Edit::SetControllerMapping { id, mapping })
}
