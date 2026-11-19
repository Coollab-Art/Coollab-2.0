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
use slots::{SlotId, TypeKind};
use table::{COLUMN_KINDS, ColumnDeclaration, CsvCells, TableSource};
use utils::{OptionExt, Result, internal_error, user_error};

// TODO(Tables) every row edit parses the whole CSV text and writes it whole,
// and so do `row_count` in `availability`, a drag in a number cell (one
// `table.set_cell` per frame) and the Table tab, again on every revision:
// all on the UI thread. The per-cell CRDT storage that replaces the CSV
// text (vault `Tables.md`) edits one cell at a time, which removes them all.

/// The table at `scene`, and the asset holding its rows.
pub fn table_of(document: &Document, scene: SceneId) -> Result<(&TableSource<AssetId>, &Asset)> {
    let Some(source) = document.scene(scene).map(|scene| scene.file_source()) else {
        return Err(user_error!("scene {scene} is no longer in the project")
            .fix("pick another table: someone may have removed this one"));
    };
    let Some(FileSource::Table(table)) = source else {
        return Err(user_error!("scene {scene} is not a table").fix("pick a table's scene"));
    };
    let asset = document
        .asset(table.rows)
        .with_internal_context(|| format!("the rows of table {scene} are not in the project"))?;
    Ok((table, asset))
}

/// The table at `scene` with the text of its rows, when the document holds
/// them.
pub fn authored_table(
    document: &Document,
    scene: SceneId,
) -> Result<(&TableSource<AssetId>, &str)> {
    let (table, asset) = table_of(document, scene)?;
    match &asset.file {
        AssetFile::Authored { text, .. } => Ok((table, text)),
        AssetFile::Stored { .. } | AssetFile::Linked { .. } => {
            Err(user_error!("the rows of table {scene} are in a file")
                .fix("run `table.make_editable` first"))
        }
    }
}

/// Available while `scene` is a table whose rows the document holds.
fn require_authored_table(ctx: &CommandContext, scene: SceneId) -> Availability {
    match authored_table(ctx.document, scene) {
        Ok(_) => Availability::Available,
        Err(error) => Availability::from(&error),
    }
}

/// Available while `scene` is a table whose rows are in a file, which
/// `table.make_editable` makes the document hold.
fn require_rows_in_file(ctx: &CommandContext, scene: SceneId) -> Availability {
    match table_of(ctx.document, scene) {
        Ok((_, asset)) if matches!(asset.file, AssetFile::Authored { .. }) => {
            Availability::Unavailable {
                reason: format!("the rows of table {scene} are editable already"),
            }
        }
        Ok(_) => Availability::Available,
        Err(error) => Availability::from(&error),
    }
}

/// Available while `scene` is a table whose rows the document holds, and
/// which has a column `column`.
fn require_column(ctx: &CommandContext, scene: SceneId, column: &SlotId) -> Availability {
    match authored_table(ctx.document, scene) {
        Ok((table, _)) if table.has_column(column) => Availability::Available,
        Ok(_) => Availability::Unavailable {
            reason: format!("table {scene} has no column `{column}`"),
        },
        Err(error) => Availability::from(&error),
    }
}

/// Unavailable while the table at `scene` has a column `column` already,
/// which another column cannot take.
fn require_column_id_free(ctx: &CommandContext, scene: SceneId, column: &SlotId) -> Availability {
    match authored_table(ctx.document, scene) {
        Ok((table, _)) if table.has_column(column) => Availability::Unavailable {
            reason: format!(
                "table {scene} has a column `{column}` already: give this one another id"
            ),
        },
        Ok(_) => Availability::Available,
        Err(error) => Availability::from(&error),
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
        Err(error) => Availability::from(&error),
    }
}

/// Available while a column can be declared as `kind` ([`COLUMN_KINDS`]).
fn require_column_kind(kind: TypeKind) -> Availability {
    match COLUMN_KINDS.contains(&kind) {
        true => Availability::Available,
        false => Availability::Unavailable {
            reason: format!(
                "a column cannot be declared as {kind:?}: declare it as one of {COLUMN_KINDS:?}"
            ),
        },
    }
}

/// How many rows the table at `scene` has, when the document holds them.
fn row_count(document: &Document, scene: SceneId) -> Result<usize> {
    let (_, text) = authored_table(document, scene)?;
    Ok(CsvCells::parse(text.as_bytes())?.rows().len())
}

/// Rewrites the rows of the table at `scene` as `edit` changes them, given
/// its columns: no recompile, the runtime reads the file again.
fn edit_rows(
    ctx: &mut CommandContext,
    scene: SceneId,
    edit: impl FnOnce(&mut CsvCells, &[ColumnDeclaration]) -> Result<()>,
) -> Result<()> {
    let (table, text) = authored_table(ctx.document, scene)?;
    let mut cells = CsvCells::parse(text.as_bytes())?;
    edit(&mut cells, &table.columns)?;
    write_rows(ctx, table.rows, &cells)
}

/// The rows of the asset `id` replaced by `cells`.
fn write_rows(ctx: &mut CommandContext, id: AssetId, cells: &CsvCells) -> Result<()> {
    let mut asset = ctx
        .document
        .asset(id)
        .with_internal_context(|| format!("writing the rows of asset {id}, which is not there"))?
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
// TODO(Tables) the rows and the schema change apart: the rows' file is
// written first, and the module compiled from the old schema reads it by
// version before the new one is compiled, failing on a column it no longer
// finds (a passing Render error: `tests::tables::a_column_added_changes_the_schema`
// fails on it). The per-cell CRDT storage keeps both in one place.
fn edit_columns(
    ctx: &mut CommandContext,
    scene: SceneId,
    edit: impl FnOnce(&mut Vec<ColumnDeclaration>, &mut CsvCells) -> Result<()>,
) -> Result<()> {
    let (table, text) = authored_table(ctx.document, scene)?;
    let mut table = table.clone();
    let mut cells = CsvCells::parse(text.as_bytes())?;
    edit(&mut table.columns, &mut cells)?;
    write_rows(ctx, table.rows, &cells)?;
    update_table_source(ctx, scene, table)
}

/// The scene `scene` reads `table` from now on, keeping its origin.
fn update_table_source(
    ctx: &mut CommandContext,
    scene: SceneId,
    table: TableSource<AssetId>,
) -> Result<()> {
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
