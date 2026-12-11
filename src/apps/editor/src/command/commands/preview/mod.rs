//! The `preview.*` group: what the Preview tab shows, and its simulation's
//! running: playing, pausing, its speed and its time, restarting it,
//! triggering an Event it reads. Rendering the graph's output at a size, into a
//! file or not, is `render.*`.

pub(in crate::command) mod recompile;
pub(in crate::command) mod restart;
pub(in crate::command) mod screenshot;
pub(in crate::command) mod seek;
pub(in crate::command) mod set_speed;
pub(in crate::command) mod show_node;
pub(in crate::command) mod show_output;
pub(in crate::command) mod toggle_playback;
pub(in crate::command) mod trigger_event;

pub use recompile::Recompile;
pub use restart::Restart;
pub use screenshot::Screenshot;
pub use seek::{Seek, SeekBy};
pub use set_speed::SetSpeed;
pub use show_node::ShowNode;
pub use show_output::ShowOutput;
pub use toggle_playback::TogglePlayback;
pub use trigger_event::TriggerEvent;

use crate::command::{Availability, CommandContext};

/// What every command that reads the previewed UiNode's output answers
/// before anything has been rendered.
pub(in crate::command) fn preview_availability(ctx: &CommandContext) -> Availability {
    if ctx.preview.has_preview() {
        Availability::Available
    } else {
        Availability::unavailable(
            "nothing has been rendered yet - add an Output node to the scene, or preview a node with `preview.show_node`",
        )
    }
}
