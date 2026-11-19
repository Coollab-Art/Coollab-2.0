//! Tables the user authors in the project: making one, and editing its rows
//! and its columns. A table's rows are a CSV asset the document holds
//! (`AssetFile::Authored`), so an edit to them rewrites the file and the
//! runtime reads it again with no recompile; its columns are its scene's
//! source, so an edit to them recompiles.

pub(in crate::command) mod add_column;
pub(in crate::command) mod add_row;
pub(in crate::command) mod made_editable;
pub(in crate::command) mod make_editable;
pub(in crate::command) mod new;
pub(in crate::command) mod remove_column;
pub(in crate::command) mod remove_row;
pub(in crate::command) mod set_cell;
pub(in crate::command) mod set_column;

pub use add_column::AddColumn;
pub use add_row::AddRow;
pub use made_editable::MadeEditable;
pub use make_editable::MakeEditable;
pub use new::New;
pub use remove_column::RemoveColumn;
pub use remove_row::RemoveRow;
pub use set_cell::SetCell;
pub use set_column::SetColumn;

use crate::command::{Availability, CommandContext};
use crate::document::{Asset, AssetFile, AssetId, Document, Edit, SceneId};
use coollab_scenes::FileSource;
use slots::SlotId;
use table::{ColumnDeclaration, CsvCells, TableSource};
use utils::{Result, internal_error};

/// The table at `scene`, and the asset holding its rows; why not, when it is
/// not one.
pub fn table_of(
    document: &Document,
    scene: SceneId,
) -> std::result::Result<(&TableSource<AssetId>, &Asset), String> {
    let Some(source) = document.scene(scene).map(|scene| scene.file_source()) else {
        return Err(format!("scene {scene} is no longer in the project"));
    };
    let Some(FileSource::Table(table)) = source else {
        return Err(format!("scene {scene} is not a table"));
    };
    let asset = document
        .asset(table.rows)
        .ok_or_else(|| format!("the rows of table {scene} are not in the project"))?;
    Ok((table, asset))
}

/// The table at `scene` with the text of its rows, when the document holds
/// them; why not otherwise.
pub fn authored_table(
    document: &Document,
    scene: SceneId,
) -> std::result::Result<(&TableSource<AssetId>, &str), String> {
    let (table, asset) = table_of(document, scene)?;
    match &asset.file {
        AssetFile::Authored { text, .. } => Ok((table, text)),
        AssetFile::Stored { .. } | AssetFile::Linked { .. } => Err(format!(
            "the rows of table {scene} are in a file: run `table.make_editable` first"
        )),
    }
}

/// Available while `scene` is a table whose rows the document holds.
fn require_authored_table(ctx: &CommandContext, scene: SceneId) -> Availability {
    match authored_table(ctx.document, scene) {
        Ok(_) => Availability::Available,
        Err(reason) => Availability::Unavailable { reason },
    }
}

/// Available while `scene` is a table whose rows the document holds, and
/// which has a column `column`.
fn require_column(ctx: &CommandContext, scene: SceneId, column: &SlotId) -> Availability {
    match authored_table(ctx.document, scene) {
        Ok((table, _)) if table.columns.iter().any(|declared| declared.id == *column) => {
            Availability::Available
        }
        Ok(_) => Availability::Unavailable {
            reason: format!("table {scene} has no column `{column}`"),
        },
        Err(reason) => Availability::Unavailable { reason },
    }
}

/// Available while `scene` is a table whose rows the document holds, and
/// which has a row `row`.
fn require_row(ctx: &CommandContext, scene: SceneId, row: usize) -> Availability {
    match row_count(ctx.document, scene) {
        Ok(count) if row < count => Availability::Available,
        Ok(count) => Availability::Unavailable {
            reason: format!("table {scene} has {count} rows, no row {row}"),
        },
        Err(reason) => Availability::Unavailable { reason },
    }
}

/// How many rows the table at `scene` has, when the document holds them;
/// why not otherwise.
fn row_count(document: &Document, scene: SceneId) -> std::result::Result<usize, String> {
    let (_, text) = authored_table(document, scene)?;
    CsvCells::parse(text.as_bytes())
        .map(|cells| cells.rows().len())
        .map_err(|error| format!("the rows of table {scene} do not read: {error}"))
}

/// Rewrites the rows of the table at `scene` as `edit` changes them, given
/// its columns: no recompile, the runtime reads the file again.
fn edit_rows(
    ctx: &mut CommandContext,
    scene: SceneId,
    edit: impl FnOnce(&mut CsvCells, &[ColumnDeclaration]) -> Result<()>,
) -> Result<()> {
    let (table, text) =
        authored_table(ctx.document, scene).map_err(|reason| internal_error!("{reason}"))?;
    let mut cells = CsvCells::parse(text.as_bytes())?;
    edit(&mut cells, &table.columns)?;
    write_rows(ctx, table.rows, &cells)
}

/// The rows of the asset `id` replaced by `cells`.
fn write_rows(ctx: &mut CommandContext, id: AssetId, cells: &CsvCells) -> Result<()> {
    let mut asset = ctx
        .document
        .asset(id)
        .ok_or_else(|| internal_error!("writing the rows of asset {id}, which is not there"))?
        .clone();
    let AssetFile::Authored { text, .. } = &mut asset.file else {
        return Err(internal_error!(
            "writing the rows of asset {id}, which the document does not hold"
        ));
    };
    *text = cells.to_csv()?;
    asset.refreshed_by = ctx.document.own_name();
    ctx.apply(Edit::UpdateAsset { id, asset })
}

/// The columns of the table at `scene`, and with them its rows, changed as
/// `edit` says: what recompiles it.
fn edit_columns(
    ctx: &mut CommandContext,
    scene: SceneId,
    edit: impl FnOnce(&mut Vec<ColumnDeclaration>, &mut CsvCells) -> Result<()>,
) -> Result<()> {
    let (table, text) =
        authored_table(ctx.document, scene).map_err(|reason| internal_error!("{reason}"))?;
    let mut table = table.clone();
    let mut cells = CsvCells::parse(text.as_bytes())?;
    edit(&mut table.columns, &mut cells)?;
    write_rows(ctx, table.rows, &cells)?;
    let origin = ctx
        .document
        .scene(scene)
        .and_then(|scene| scene.origin())
        .cloned();
    ctx.apply(Edit::UpdateFileScene {
        id: scene,
        origin,
        source: FileSource::Table(table),
    })
}
