//! The `preview.*` group: what the Preview tab shows, and its simulation's
//! running: playing, pausing, its speed and its time, resetting it,
//! triggering an Event it reads. Rendering the graph's output at a size, into a
//! file or not, is `render.*`.

pub(in crate::command) mod pause;
pub(in crate::command) mod play;
pub(in crate::command) mod recompile;
pub(in crate::command) mod reset_time;
pub(in crate::command) mod resume_after_gpu_crash;
pub(in crate::command) mod screenshot;
pub(in crate::command) mod seek;
pub(in crate::command) mod set_speed;
pub(in crate::command) mod show_output;
pub(in crate::command) mod trigger_event;

pub use pause::Pause;
pub use play::Play;
pub use recompile::Recompile;
pub use reset_time::ResetTime;
pub use resume_after_gpu_crash::ResumeAfterGpuCrash;
pub use screenshot::Screenshot;
pub use seek::{Seek, SeekBy};
pub use set_speed::SetSpeed;
pub(crate) use set_speed::speed_availability;
pub use show_output::ShowOutput;
pub use trigger_event::TriggerEvent;

use crate::command::{Availability, CommandContext};

/// What every command that reads the previewed UiNode's output answers
/// before anything has been rendered.
pub(in crate::command) fn preview_availability(ctx: &CommandContext) -> Availability {
    if ctx.preview.has_preview() {
        Availability::Available
    } else {
        Availability::unavailable(
            "nothing has been rendered yet - add an Output node to the scene, and wire what to see into it",
        )
    }
}
