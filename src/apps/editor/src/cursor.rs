//! What the window lets a widget do with the mouse cursor: move it, lock it
//! in place. A number's drag hides the cursor and moves it back to where it
//! was pressed each frame, or locks it where moving it is refused (Wayland);
//! where neither is granted it leaves the cursor visible, since a hidden
//! cursor that cannot be put back would read as a jump on the next frame.

use egui::{Context, Id, ViewportCommand};
use winit::dpi::PhysicalPosition;
use winit::window::{CursorGrabMode, Window};

/// What the platform granted so far. Starts from what it is known to grant
/// and loses a capability the first time a command using it is refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerCapabilities {
    /// The cursor can be moved (`ViewportCommand::CursorPosition`).
    pub can_warp: bool,
    /// The cursor can be locked in place (`CursorGrab::Locked`).
    pub can_lock: bool,
}

impl PointerCapabilities {
    /// What the window recorded; with no window (an editor test), moving the
    /// cursor is taken as granted, as on Windows.
    pub fn read(ctx: &Context) -> Self {
        ctx.data(|data| data.get_temp(id())).unwrap_or(Self {
            can_warp: true,
            can_lock: false,
        })
    }

    fn write(self, ctx: &Context) {
        ctx.data_mut(|data| data.insert_temp(id(), self));
    }
}

fn id() -> Id {
    Id::unique("pointer_capabilities")
}

/// Records what `window`'s platform grants before anything is tried:
/// Wayland moves the cursor only while locked; locking is macOS's and
/// Wayland's, not Windows' nor X11's.
pub fn record_platform_capabilities(window: &Window, ctx: &Context) {
    let is_wayland = is_wayland(window);
    PointerCapabilities {
        can_warp: !is_wayland,
        can_lock: is_wayland || cfg!(target_os = "macos"),
    }
    .write(ctx);
}

#[cfg(target_os = "linux")]
fn is_wayland(window: &Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    window
        .window_handle()
        .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)))
}

#[cfg(not(target_os = "linux"))]
fn is_wayland(_window: &Window) -> bool {
    false
}

/// Applies `command` when it is one about the cursor, recording a refused
/// one in [`PointerCapabilities`]. Returns false, applying nothing, for a
/// command not about the cursor.
pub fn try_apply_cursor_command(window: &Window, ctx: &Context, command: &ViewportCommand) -> bool {
    match command {
        ViewportCommand::CursorVisible(visible) => window.set_cursor_visible(*visible),
        ViewportCommand::CursorGrab(grab) => {
            let mode = match grab {
                egui::viewport::CursorGrab::None => CursorGrabMode::None,
                egui::viewport::CursorGrab::Confined => CursorGrabMode::Confined,
                egui::viewport::CursorGrab::Locked => CursorGrabMode::Locked,
            };
            if window.set_cursor_grab(mode).is_err() && mode == CursorGrabMode::Locked {
                PointerCapabilities {
                    can_lock: false,
                    ..PointerCapabilities::read(ctx)
                }
                .write(ctx);
            }
        }
        ViewportCommand::CursorPosition(position) => {
            let pixels_per_point = ctx.pixels_per_point();
            let physical = PhysicalPosition::new(
                f64::from(position.x * pixels_per_point),
                f64::from(position.y * pixels_per_point),
            );
            if window.set_cursor_position(physical).is_err() {
                PointerCapabilities {
                    can_warp: false,
                    ..PointerCapabilities::read(ctx)
                }
                .write(ctx);
            }
        }
        _ => return false,
    }
    true
}
