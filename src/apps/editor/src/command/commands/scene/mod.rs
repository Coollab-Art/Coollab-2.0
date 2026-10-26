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

use crate::command::{Availability, CommandContext};
use crate::document::{Edit, LibraryCopy, SceneId};
use utils::{OptionExt, Result};

/// Available only while `scene` is in the document.
fn require_scene(ctx: &CommandContext, scene: SceneId) -> Availability {
    match ctx.document.scene(scene) {
        Some(_) => Availability::Available,
        None => Availability::Unavailable {
            reason: format!("scene {scene} is no longer in the project"),
        },
    }
}

/// Replaces the copy at `scene` with the library's version of its entry.
fn update_from_library(ctx: &mut CommandContext, scene: SceneId) -> Result<()> {
    let catalog = ctx.document.catalog();
    let copy = catalog
        .copy(scene)
        .with_internal_context(|| format!("updating scene {scene}, which is no library copy"))?;
    let entry = copy
        .update_in(ctx.library)
        .with_internal_context(|| format!("updating {}, which is up to date", copy.name))?;
    let copy = LibraryCopy::of(entry)
        .with_internal_context(|| format!("the library's {} has no source", copy.name))?;
    let definition = entry.clone();
    ctx.apply(Edit::UpdateCopy {
        id: scene,
        copy,
        definition,
    })
}
