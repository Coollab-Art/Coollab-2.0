//! The cursor while a number is dragged: hidden, so it never stops at a
//! screen edge, and back where it was pressed when the drag ends - Blender's
//! way. Each frame the cursor is moved back to the press, and its travel
//! since is the drag's: in points, with the acceleration the user knows, so a
//! declared speed means the same with every mouse. Where it cannot be moved
//! (Wayland) it is locked and the mouse's own movement read; where neither
//! is granted it stays visible (`PointerCapabilities`). See `299-Number Widget.md`.

use crate::cursor::PointerCapabilities;
use egui::viewport::CursorGrab;
use egui::{Context, Event, Id, Pos2, Ui, Vec2, ViewportCommand};
use std::sync::Arc;

/// The cursor a drag hid, kept in the context's memory so it comes back even
/// when the widget that hid it is no longer drawn.
#[derive(Clone, Copy, Debug)]
struct HiddenCursor {
    /// The widget whose drag hid it.
    owner: Id,
    press: Pos2,
    /// Where the pointer was last frame, for a frame whose move back to the
    /// press has not arrived yet.
    last_pointer_pos: Pos2,
    locked: bool,
}

fn id() -> Id {
    Id::new("number_widget_hidden_cursor")
}

/// Hides the cursor for the drag `owner` began at `press`, when the platform
/// can bring it back.
pub fn hide(ctx: &Context, owner: Id, press: Pos2) {
    let capabilities = PointerCapabilities::read(ctx);
    let locked = !capabilities.can_warp && capabilities.can_lock;
    if !(capabilities.can_warp || locked) {
        return;
    }
    ctx.send_viewport_cmd(ViewportCommand::CursorVisible(false));
    if locked {
        ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::Locked));
    }
    let hidden = HiddenCursor {
        owner,
        press,
        last_pointer_pos: press,
        locked,
    };
    ctx.data_mut(|data| data.insert_temp(id(), hidden));
}

/// How far the pointer travelled this frame: since the press when the cursor
/// was moved back there, the mouse's own movement when it is locked, else
/// the pointer's move.
pub fn travel(ui: &Ui) -> Vec2 {
    let ctx = ui.ctx();
    let Some(mut hidden) = ctx.data(|data| data.get_temp::<HiddenCursor>(id())) else {
        return ui.input(|input| input.pointer.delta());
    };
    if hidden.locked {
        return ui.input(|input| input.pointer.motion().unwrap_or_default());
    }
    let (latest, moved_back) = ui.input(|input| {
        let moved_back = input.events.iter().any(
            |event| matches!(event, Event::PointerMoved(at) if at.distance(hidden.press) < 0.5),
        );
        (input.pointer.latest_pos(), moved_back)
    });
    let Some(latest) = latest else {
        return Vec2::ZERO;
    };
    let from = if moved_back {
        hidden.press
    } else {
        hidden.last_pointer_pos
    };
    hidden.last_pointer_pos = latest;
    ctx.data_mut(|data| data.insert_temp(id(), hidden));
    if latest != hidden.press {
        ctx.send_viewport_cmd(ViewportCommand::CursorPosition(hidden.press));
    }
    latest - from
}

/// Shows the cursor again, where the drag began.
pub fn restore(ctx: &Context) {
    let Some(hidden) = ctx.data_mut(|data| {
        let hidden = data.get_temp::<HiddenCursor>(id());
        data.remove::<HiddenCursor>(id());
        hidden
    }) else {
        return;
    };
    // Before unlocking: Wayland moves the cursor only while it is locked.
    ctx.send_viewport_cmd(ViewportCommand::CursorPosition(hidden.press));
    if hidden.locked {
        ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::None));
    }
    ctx.send_viewport_cmd(ViewportCommand::CursorVisible(true));
}

/// Brings the cursor back at the end of any frame where the widget that hid
/// it no longer drags (it stopped being drawn mid-drag, the window lost the
/// mouse): installed once per context.
pub fn install_cursor_guard(ctx: &Context) {
    ctx.on_end_pass(
        "number_widget_cursor_guard",
        Arc::new(|ui: &mut Ui| {
            let ctx = ui.ctx();
            let owner = ctx.data(|data| {
                data.get_temp::<HiddenCursor>(id())
                    .map(|hidden| hidden.owner)
            });
            if owner.is_some_and(|owner| ctx.dragged_id() != Some(owner)) {
                restore(ctx);
            }
        }),
    );
}
