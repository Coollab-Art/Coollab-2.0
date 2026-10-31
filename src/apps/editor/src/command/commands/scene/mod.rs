pub(in crate::command) mod add;
pub(in crate::command) mod add_exported;
pub(in crate::command) mod delete;
pub(in crate::command) mod export;
pub(in crate::command) mod export_dialog;
pub(in crate::command) mod import;
pub(in crate::command) mod import_dialog;
pub(in crate::command) mod rename;
pub(in crate::command) mod show;
pub(in crate::command) mod update_all_from_library;
pub(in crate::command) mod update_from_library;

pub use add::Add;
pub use add_exported::AddExported;
pub use delete::Delete;
pub use export::Export;
pub use export_dialog::ExportDialog;
pub use import::Import;
pub use import_dialog::ImportDialog;
pub use rename::Rename;
pub use show::Show;
pub use update_all_from_library::UpdateAllFromLibrary;
pub use update_from_library::UpdateFromLibrary;

use super::require_scene;
use crate::command::CommandContext;
use crate::document::SceneId;
use utils::{OptionExt, Result};

/// Replaces the scene at `scene` with the library's version of what it was
/// placed from.
fn update_from_library(ctx: &mut CommandContext, scene: SceneId) -> Result<()> {
    let entry = ctx
        .document
        .update_in(scene, ctx.library)
        .with_internal_context(|| format!("updating scene {scene}, which is up to date"))?;
    for edit in ctx.document.update_edits(scene, entry)? {
        ctx.apply(edit)?;
    }
    Ok(())
}
