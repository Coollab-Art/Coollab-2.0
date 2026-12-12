//! The project's controller mappings: mapping a control onto a UiNode's input,
//! removing a mapping, and editing what it does - each an edit of the
//! document, undone and synced like any other (`document::controller_mappings`)
//! - learning one from the next control moved, and moving the virtual
//! controller.

pub(in crate::command) mod drive_value;
pub(in crate::command) mod learn;
pub(in crate::command) mod map;
pub(in crate::command) mod move_virtual_slider;
pub(in crate::command) mod press_virtual_button;
pub(in crate::command) mod remove;
pub(in crate::command) mod set_action;
pub(in crate::command) mod set_range;
pub(in crate::command) mod set_takeover;
pub(in crate::command) mod stop_learning;
pub(in crate::command) mod toggle_learn_mode;
pub(in crate::command) mod toggle_virtual_controller;
pub(in crate::command) mod toggle_window;

pub use drive_value::DriveValue;
pub use learn::Learn;
pub use map::Map;
pub use move_virtual_slider::MoveVirtualSlider;
pub use press_virtual_button::PressVirtualButton;
pub use remove::Remove;
pub use set_action::SetAction;
pub use set_range::SetRange;
pub use set_takeover::SetTakeover;
pub use stop_learning::StopLearning;
pub use toggle_learn_mode::ToggleLearnMode;
pub use toggle_virtual_controller::ToggleVirtualController;
pub use toggle_window::ToggleWindow;

use crate::command::commands::require_nodes;
use crate::command::{Availability, CommandContext};
use crate::document::{ControllerMapping, Edit, MappingId, NodeId, input_id, is_mappable};
use control::Action;
use slots::SlotId;
use utils::{OptionExt, Result};

/// Available while a control can be mapped onto the input `pin` of `node`: a
/// single value a control can drive, nothing wired into it.
fn require_mappable(ctx: &CommandContext, node: NodeId, pin: &SlotId) -> Availability {
    let Some(ui_node) = ctx.document.node(node) else {
        return require_nodes(ctx, [&node]);
    };
    let input = input_id(pin.as_str());
    let Some(slot) = ui_node.payload.scene_input(input) else {
        return Availability::unavailable(format!("node {node} has no pin named \"{pin}\""));
    };
    if !is_mappable(&ui_node.payload, slot) {
        return Availability::unavailable(format!(
            "pin \"{pin}\" takes a {}, which no single control can drive: map a number, an integer, a Bool, an Enum or an Event",
            ui_node.payload.shown_type(slot)
        ));
    }
    if ctx.document.wired_inputs(node).contains(&input) {
        return Availability::unavailable(format!(
            "a wire feeds pin \"{pin}\": a controller drives only a value nothing is wired into"
        ));
    }
    Availability::Available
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
    match mapping.mapping.verify_action(action) {
        Ok(()) => Availability::Available,
        Err(error) => Availability::from(&error),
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
