pub(in crate::command) mod add;
pub(in crate::command) mod add_exported;
pub(in crate::command) mod delete;
pub(in crate::command) mod export;
pub(in crate::command) mod export_dialog;
pub(in crate::command) mod import;
pub(in crate::command) mod import_dialog;
pub(in crate::command) mod rename;
pub(in crate::command) mod set_follows_origin;
pub(in crate::command) mod show;
pub(in crate::command) mod update_all_from_origin;
pub(in crate::command) mod update_from_origin;

pub use add::Add;
pub use add_exported::AddExported;
pub use delete::Delete;
pub use export::Export;
pub use export_dialog::ExportDialog;
pub use import::Import;
pub use import_dialog::ImportDialog;
pub use rename::Rename;
pub use set_follows_origin::SetFollowsOrigin;
pub use show::Show;
pub use update_all_from_origin::UpdateAllFromOrigin;
pub use update_from_origin::UpdateFromOrigin;

use super::require_scene;
use crate::command::CommandContext;
use crate::document::SceneId;
use utils::{OptionExt, Result};

/// Brings the scene at `scene` to the newer version of what it came from:
/// the library's, or its file's as the last check read it.
fn update_from_origin(ctx: &mut CommandContext, scene: SceneId) -> Result<()> {
    let version = ctx
        .origins
        .updates
        .get(&scene)
        .with_internal_context(|| format!("updating scene {scene}, which is up to date"))?
        .clone();
    for edit in ctx.document.update_edits(scene, version)? {
        ctx.apply(edit)?;
    }
    // The rule changed is the most recent change: its UiNodes win.
    let placing = ctx.document.nodes_placing(&[scene]);
    ctx.resolve_particle_conflicts(&placing.into_iter().collect())
}
