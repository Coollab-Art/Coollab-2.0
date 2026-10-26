pub(in crate::command) mod add;
pub(in crate::command) mod delete;
pub(in crate::command) mod rename;
pub(in crate::command) mod show;

pub use add::Add;
pub use delete::Delete;
pub use rename::Rename;
pub use show::Show;

use crate::command::{Availability, CommandContext};
use crate::document::SceneId;

/// Available only while `scene` is in the document.
fn require_scene(ctx: &CommandContext, scene: SceneId) -> Availability {
    match ctx.document.scene(scene) {
        Some(_) => Availability::Available,
        None => Availability::Unavailable {
            reason: format!("scene {scene} is no longer in the project"),
        },
    }
}
