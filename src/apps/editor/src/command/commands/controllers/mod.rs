//! The project's controller mappings: mapping a control onto a value it can drive,
//! removing a mapping, and editing what it does - each an edit of the
//! document, undone and synced like any other (`document::controller_mappings`)
//! - and learning one from the next control moved.

pub(in crate::command) mod drive_value;
pub(in crate::command) mod learn;
pub(in crate::command) mod map;
pub(in crate::command) mod remove;
pub(in crate::command) mod set_action;
pub(in crate::command) mod set_learn_mode;
pub(in crate::command) mod set_range;
pub(in crate::command) mod set_reading;
pub(in crate::command) mod set_takeover;
pub(in crate::command) mod stop_learning;

pub use drive_value::DriveValue;
pub use learn::Learn;
pub use map::Map;
pub use remove::Remove;
pub use set_action::SetAction;
pub use set_learn_mode::SetLearnMode;
pub use set_range::SetRange;
pub use set_reading::SetReading;
pub use set_takeover::SetTakeover;
pub use stop_learning::StopLearning;

use crate::command::{Availability, CommandContext};
use crate::document::{ControllerMapping, Edit, MappingId, ValueAddress};
use crate::mappable_value::ValueSources;
use control::{Action, MappedRange, Takeover};
use utils::{OptionExt, Result};

/// Available while a control can be mapped onto the value at `target`: a single value a control
/// can drive - an input of a UiNode, nothing wired into it, or the preview's.
fn require_mappable(ctx: &CommandContext, target: &ValueAddress) -> Availability {
    Availability::from(&target.resolve(ValueSources::of(ctx.document, ctx.preview.clock())))
}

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
    Availability::from(&mapping.mapping.verify_action(action))
}

/// The range and the takeover of the mapping `id`'s continuous action, or why it has none.
fn continuous_of<'a>(
    ctx: &'a CommandContext,
    id: MappingId,
) -> std::result::Result<(&'a MappedRange, Takeover), Availability> {
    let Some(mapping) = ctx.document.controller_mapping(id) else {
        return Err(require_mapping(ctx, id));
    };
    match &mapping.mapping.action {
        Action::Continuous { range, takeover } => Ok((range, *takeover)),
        Action::Button(_) => Err(Availability::unavailable(
            "this mapping acts on presses, with no range nor takeover: give it a continuous action with `controllers.set_action`",
        )),
    }
}

/// [`continuous_of`], once availability found it.
fn found_continuous(ctx: &CommandContext, id: MappingId) -> Result<(MappedRange, Takeover)> {
    let (range, takeover) = continuous_of(ctx, id).ok().with_internal_context(|| {
        format!("mapping {id}, which availability found continuous, is not")
    })?;
    Ok((range.clone(), takeover))
}

/// Gives the mapping `id`, which availability found, the action `action`.
fn set_action(ctx: &mut CommandContext, id: MappingId, action: Action) -> Result<()> {
    let mut mapping = found_mapping(ctx, id)?;
    mapping.mapping.action = action;
    ctx.apply(Edit::SetControllerMapping { id, mapping })
}

/// The mapping `id`, which availability found.
fn found_mapping(ctx: &CommandContext, id: MappingId) -> Result<ControllerMapping> {
    let mapping = (ctx.document.controller_mapping(id))
        .with_internal_context(|| format!("mapping {id}, which availability found, is gone"))?;
    Ok(mapping.clone())
}
