pub(in crate::command) mod add;
pub(in crate::command) mod add_exported;
pub(in crate::command) mod delete;
pub(in crate::command) mod export;
pub(in crate::command) mod export_dialog;
pub(in crate::command) mod import;
pub(in crate::command) mod import_dialog;
pub(in crate::command) mod rename;
pub(in crate::command) mod reveal_file;
pub(in crate::command) mod set_follows_origin;
pub(in crate::command) mod set_metadata;
pub(in crate::command) mod set_particle_shape;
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
pub use set_follows_origin::SetFollowsOrigin;
pub use set_metadata::SetMetadata;
pub use set_particle_shape::SetParticleShape;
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
    // Its new version may place others.
    super::copy_default_functions(ctx, scene)
}
