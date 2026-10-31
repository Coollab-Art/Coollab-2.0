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
use crate::project::OriginUpdate;
use std::collections::BTreeSet;
use utils::{Result, internal_error};

/// Brings the scene at `scene` to the newer version of what it came from:
/// the library's, or its file's as the last check read it.
fn update_from_origin(ctx: &mut CommandContext, scene: SceneId) -> Result<()> {
    let edits = match (
        ctx.document.update_in(scene, ctx.library),
        ctx.origins.updates.get(&scene),
    ) {
        (Some(entry), _) => ctx.document.update_edits(scene, entry)?,
        (None, Some(OriginUpdate::Isf(source))) => {
            ctx.document.isf_file_update_edits(scene, source)?
        }
        (None, Some(OriginUpdate::Image { content_hash })) => {
            ctx.document.image_file_update_edits(scene, *content_hash)?
        }
        (None, None) => {
            return Err(internal_error!(
                "updating scene {scene}, which is up to date"
            ));
        }
    };
    for edit in edits {
        ctx.apply(edit)?;
    }
    Ok(())
}

/// The scenes whose origin holds something newer: the library, or the file
/// they came from.
fn outdated(ctx: &CommandContext) -> BTreeSet<SceneId> {
    let mut outdated = ctx.document.outdated_copies(ctx.library);
    outdated.extend(ctx.origins.updates.keys());
    outdated
}
