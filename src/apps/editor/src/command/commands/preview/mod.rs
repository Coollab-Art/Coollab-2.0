//! The `preview.*` group: what the Preview tab shows. Rendering the graph's
//! output at a size, into a file or not, is `render.*`.

pub(in crate::command) mod recompile;
pub(in crate::command) mod restart;
pub(in crate::command) mod screenshot;

pub use recompile::Recompile;
pub use restart::Restart;
pub use screenshot::Screenshot;

use crate::command::{Availability, CommandContext};

/// What every command that reads the previewed UiNode's output answers
/// before anything has been rendered.
pub(in crate::command) fn preview_availability(ctx: &CommandContext) -> Availability {
    if ctx.preview.has_preview() {
        Availability::Available
    } else {
        Availability::Unavailable {
            reason:
                "nothing has been rendered yet - select a node so the preview has something to show"
                    .to_owned(),
        }
    }
}
