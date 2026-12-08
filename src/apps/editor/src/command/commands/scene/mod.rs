pub(in crate::command) mod add;
pub(in crate::command) mod add_exported;
pub(in crate::command) mod delete;
pub(in crate::command) mod export;
pub(in crate::command) mod export_dialog;
pub(in crate::command) mod import;
pub(in crate::command) mod import_dialog;
pub(in crate::command) mod rename;
pub(in crate::command) mod reveal_file;
pub(in crate::command) mod set_metadata;
pub(in crate::command) mod set_particle_shape;
pub(in crate::command) mod set_resolution_scale;
pub(in crate::command) mod show;
pub(in crate::command) mod update_all_from_origin;
pub(in crate::command) mod update_from_origin;

pub use add::{Add, NewScene};
pub use add_exported::AddExported;
pub use delete::Delete;
pub use export::Export;
pub use export_dialog::ExportDialog;
pub use import::Import;
pub use import_dialog::ImportDialog;
pub use rename::Rename;
pub use reveal_file::RevealFile;
pub use set_metadata::SetMetadata;
pub use set_particle_shape::SetParticleShape;
pub use set_resolution_scale::SetResolutionScale;
pub use show::Show;
pub use update_all_from_origin::UpdateAllFromOrigin;
pub use update_from_origin::UpdateFromOrigin;

use super::require_scene;
use crate::command::CommandContext;
use crate::document::SceneId;
use utils::{OptionExt, Result};

/// Brings each of `scenes` to the newer version of what it came from - the library's, or its
/// file's as the last check read it - in one batch, whatever their order
/// (`Document::update_edits`).
pub(in crate::command) fn update_from_origin(
    ctx: &mut CommandContext,
    scenes: impl IntoIterator<Item = SceneId>,
) -> Result<()> {
    let versions = (scenes.into_iter())
        .map(|scene| {
            let update = (ctx.origins.updates.get(&scene))
                .with_internal_context(|| format!("updating scene {scene}, which is up to date"))?;
            Ok((scene, ctx.origins.new_version(update, ctx.library)?))
        })
        .collect::<Result<Vec<_>>>()?;
    for edit in ctx.document.update_edits(versions, ctx.library)? {
        ctx.apply(edit)?;
    }
    Ok(())
}
