//! The `preview.*` group: what the Preview tab shows. Rendering the graph's
//! output at a size, into a file or not, is `render.*`.

pub(in crate::command) mod recompile;
pub(in crate::command) mod restart;
pub(in crate::command) mod screenshot;
pub(in crate::command) mod show_node;
pub(in crate::command) mod show_output;

pub use recompile::Recompile;
pub use restart::Restart;
pub use screenshot::Screenshot;
pub use show_node::ShowNode;
pub use show_output::ShowOutput;

use crate::command::{Availability, CommandContext};

/// What every command that reads the previewed UiNode's output answers
/// before anything has been rendered.
pub(in crate::command) fn preview_availability(ctx: &CommandContext) -> Availability {
    if ctx.preview.has_preview() {
        Availability::Available
    } else {
        Availability::Unavailable {
            reason:
                "nothing has been rendered yet - add an Output node to the scene, or preview a node with `preview.show_node`"
                    .to_owned(),
        }
    }
}
