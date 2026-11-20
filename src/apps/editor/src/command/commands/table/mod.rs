//! Tables the user authors in the project: making one, editing its cells,
//! rows and columns, making an imported CSV's editable, and exporting one as
//! a CSV. An authored table's cells are the document's
//! (`document::store`): a cell or row edit is a data change the module reads
//! again by the table's version, with no recompile; a column edit changes
//! its scene's interface, and recompiles.

pub(in crate::command) mod add_column;
pub(in crate::command) mod add_row;
pub(in crate::command) mod export_csv;
pub(in crate::command) mod export_csv_and_overwrite;
pub(in crate::command) mod export_csv_dialog;
pub(in crate::command) mod made_editable;
pub(in crate::command) mod make_editable;
pub(in crate::command) mod new;
pub(in crate::command) mod remove_column;
pub(in crate::command) mod remove_row;
pub(in crate::command) mod set_cell;
pub(in crate::command) mod set_column;

pub use add_column::AddColumn;
pub use add_row::AddRow;
pub use export_csv::ExportCsv;
pub use export_csv_and_overwrite::ExportCsvAndOverwrite;
pub use export_csv_dialog::ExportCsvDialog;
pub use made_editable::MadeEditable;
pub use make_editable::MakeEditable;
pub use new::New;
pub use remove_column::RemoveColumn;
pub use remove_row::RemoveRow;
pub use set_cell::SetCell;
pub use set_column::SetColumn;

use crate::command::{Availability, CommandCompletion, CommandContext};
use crate::document::{AssetId, AuthoredNode, Document, SceneId};
use crate::node_graph::NodeGraphState;
use crate::preview_png::WriteMode;
use crate::random::random_u64;
use coollab_scenes::FormatSource;
use slots::{SlotId, TypeKind};
use std::path::{Path, PathBuf};
use table::{AuthoredTable, COLUMN_KINDS, Column, RowId, RowsLocation, TableSource, column_type};
use utils::{Result, ResultExt, user_error};

// Why a command acting on a table defaults to the one shown:
// `191-Command Buttons and Key Bindings.md`.
/// The table the Table tab shows: the scene of the UiNode the preview
/// renders, when it places a table, authored or read from a CSV file.
pub fn shown_table(document: &Document, node_graph: &NodeGraphState) -> Option<SceneId> {
    let node = node_graph.preview_root(document)?;
    let AuthoredNode::Scene(placed) = document.node(node)?.payload.authored();
    let scene = placed.scene;
    let is_table =
        document.scene(scene)?.table().is_some() || csv_table_of(document, scene).is_ok();
    is_table.then_some(scene)
}

/// `scene`, or the table the Table tab shows when left out.
fn scene_or_shown(ctx: &CommandContext, scene: Option<SceneId>) -> Result<SceneId> {
    match scene {
        Some(scene) => Ok(scene),
        None => shown_table(ctx.document, ctx.node_graph).ok_or_else(|| {
            user_error!("no table is shown").fix("select a table's node, or name its scene")
        }),
    }
}

/// The authored table at `scene`.
pub fn table_of(document: &Document, scene: SceneId) -> Result<&AuthoredTable> {
    let Some(in_project) = document.scene(scene) else {
        return Err(user_error!("scene {scene} is no longer in the project")
            .fix("pick another table: someone may have removed this one"));
    };
    if let Some(table) = in_project.table() {
        return Ok(table);
    }
    match csv_table_of(document, scene) {
        Ok(_) => Err(user_error!("the rows of table {scene} are in a CSV file")
            .fix("run `table.make_editable` first")),
        Err(error) => Err(error),
    }
}

/// The table at `scene` read from a CSV file: one imported, not yet made
/// editable.
pub fn csv_table_of(document: &Document, scene: SceneId) -> Result<&TableSource<AssetId>> {
    let source = document
        .scene(scene)
        .and_then(|scene| scene.format_source());
    match source {
        Some(FormatSource::Table(
            table @ TableSource {
                rows: RowsLocation::Csv(_),
                ..
            },
        )) => Ok(table),
        _ => Err(user_error!("scene {scene} is not a table").fix("pick a table's scene")),
    }
}

/// The column of the table at `scene` whose member is `column`.
fn column_of<'a>(document: &'a Document, scene: SceneId, column: &SlotId) -> Result<&'a Column> {
    let found = table_of(document, scene)?
        .columns_by_slot_id()
        .remove(column);
    found.ok_or_else(|| {
        user_error!("table {scene} has no column `{column}`")
            .fix("pick one of its columns: someone may have removed this one")
    })
}

/// The id of row `row` (from 0) of the table at `scene`.
fn row_id(document: &Document, scene: SceneId, row: usize) -> Result<RowId> {
    let table = table_of(document, scene)?;
    let found = table.rows.get(row).map(|row| row.id);
    found.ok_or_else(|| {
        user_error!("table {scene} has {} rows, no row {row}", table.rows.len())
            .fix("pick one of its rows: someone may have removed this one")
    })
}

/// Available while `scene` (the table shown when left out) is an authored
/// table.
fn require_table(ctx: &CommandContext, scene: Option<SceneId>) -> Availability {
    match scene_or_shown(ctx, scene).and_then(|scene| table_of(ctx.document, scene)) {
        Ok(_) => Availability::Available,
        Err(error) => Availability::from(&error),
    }
}

/// Available while `scene` (the table shown when left out) is a table whose
/// rows are in a CSV file, which `table.make_editable` makes the document
/// hold.
fn require_csv_table(ctx: &CommandContext, scene: Option<SceneId>) -> Availability {
    let scene = match scene_or_shown(ctx, scene) {
        Ok(scene) => scene,
        Err(error) => return Availability::from(&error),
    };
    if ctx
        .document
        .scene(scene)
        .is_some_and(|scene| scene.table().is_some())
    {
        return Availability::Unavailable {
            reason: format!("the rows of table {scene} are editable already"),
        };
    }
    match csv_table_of(ctx.document, scene) {
        Ok(_) => Availability::Available,
        Err(error) => Availability::from(&error),
    }
}

/// Available while `scene` is an authored table with a column `column`.
fn require_column(ctx: &CommandContext, scene: SceneId, column: &SlotId) -> Availability {
    match column_of(ctx.document, scene, column) {
        Ok(_) => Availability::Available,
        Err(error) => Availability::from(&error),
    }
}

/// Available while `scene` is an authored table with a row `row`.
fn require_row(ctx: &CommandContext, scene: SceneId, row: usize) -> Availability {
    match row_id(ctx.document, scene, row) {
        Ok(_) => Availability::Available,
        Err(error) => Availability::from(&error),
    }
}

/// Available while a column can be declared as `kind` ([`COLUMN_KINDS`]),
/// with alpha `with_alpha`.
fn require_column_type(kind: TypeKind, with_alpha: bool) -> Availability {
    if !COLUMN_KINDS.contains(&kind) {
        return Availability::Unavailable {
            reason: format!(
                "a column cannot be declared as {kind:?}: declare it as one of {COLUMN_KINDS:?}"
            ),
        };
    }
    match column_type(kind, with_alpha).column_encoding() {
        Ok(_) => Availability::Available,
        Err(error) => Availability::from(&error),
    }
}

/// A fresh id for a column or a row, drawn at random so two people adding
/// one at once never draw the same.
fn new_id() -> Result<u64> {
    random_u64().context("could not draw a random id for a table's column or row")
}

/// Writes the authored table at `scene` as a CSV at `path`, encoded and
/// written off the UI thread.
fn start_csv_export(
    ctx: &mut CommandContext,
    scene: SceneId,
    path: &Path,
    mode: WriteMode,
) -> Result<CommandCompletion> {
    let table = table_of(ctx.document, scene)?.clone();
    let handle = ctx.tasks.spawn(export_csv::task::WriteCsv {
        path: PathBuf::from(path),
        table,
        mode,
    })?;
    Ok(CommandCompletion::Pending(handle))
}
