//! Tables the user authors in the project: making one, editing its cells,
//! rows and columns, making an imported CSV's editable, and exporting one as
//! a CSV. An authored table's cells are the document's
//! (`document::store`): a cell or row edit is a data change the module reads
//! again by the table's version, with no recompile; a column edit changes
//! its scene's interface, and recompiles. The rows and cells of a table a UiNode holds for one
//! of its Table inputs (`TableAt::NodeInput`, a Keyframes' keys) are edited alike, its columns
//! never: they are its input's.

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
use crate::document::{AssetId, Document, Edit, NodeId, SceneId, TableAt};
use crate::node_graph::NodeGraphState;
use crate::preview_png::WriteMode;
use crate::random::random_u64;
use coollab_scenes::{CopySource, SceneCopySource};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{SlotId, SlotPath, TableRows, ValueType};
use std::borrow::Cow;
use std::fmt;
use std::path::{Path, PathBuf};
use table::{
    AuthoredTable, COLUMN_VALUE_TYPES, Column, ColumnAlpha, RowId, RowsLocation, TableSource,
    column_type,
};
use utils::{Result, ResultExt, user_error};

// Why a command acting on a table defaults to the one shown:
// `191-Command Buttons and Key Bindings.md`.
/// The table the Table tab shows: the scene of the UiNode last selected on
/// its own, when it places a table, authored or read from a CSV file.
pub fn shown_table(document: &Document, node_graph: &NodeGraphState) -> Option<SceneId> {
    let node = node_graph.last_single_selection(document)?;
    let scene = document.node(node)?.payload.scene()?;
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
    let source = document.scene(scene).and_then(|scene| scene.copy_source());
    match source {
        Some(CopySource::Scene(SceneCopySource::Table(
            table @ TableSource {
                rows: RowsLocation::Csv(_),
                ..
            },
        ))) => Ok(table),
        _ => Err(user_error!("scene {scene} is not a table").fix("pick a table's scene")),
    }
}

/// A row of a table: by its index (from 0), as a person or an agent names it, or by its id, which
/// a widget knows a row by across the edits moving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum RowAt {
    Index(usize),
    Id(#[schemars(with = "String")] RowId),
}

impl fmt::Display for RowAt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RowAt::Index(index) => write!(formatter, "row {index}"),
            RowAt::Id(id) => write!(formatter, "row {id}"),
        }
    }
}

/// The table at `at` as an edit of it finds it: a UiNode's input holding none yet reads the rows
/// its input declares, under the ids [`hold_table`] keeps.
pub fn table_at_or_declared<'a>(
    document: &'a Document,
    at: &TableAt,
) -> Result<Cow<'a, AuthoredTable>> {
    match at {
        TableAt::Scene(scene) => table_of(document, *scene).map(Cow::Borrowed),
        TableAt::NodeInput { node, slot } => match document.authored_table(at) {
            Some(table) => Ok(Cow::Borrowed(table)),
            None => declared_table(document, *node, slot).map(Cow::Owned),
        },
    }
}

/// The table the input `slot` of the UiNode `node` reads while it holds none: the rows its input
/// declares ([`AuthoredTable::of_declared`]).
fn declared_table(document: &Document, node: NodeId, slot: &SlotPath) -> Result<AuthoredTable> {
    let ui_node = document.node(node).ok_or_else(|| {
        user_error!("node {node} is no longer in the project")
            .fix("pick another node: someone may have removed this one")
    })?;
    let input = (ui_node.payload.interface())
        .and_then(|interface| interface.input(slot.slot.as_str()))
        .ok_or_else(|| {
            user_error!("node {node} has no input '{slot}'")
                .fix("pick one of its inputs: its scene may have changed")
        })?;
    let named = (input.contract.slot_type().named_table()).ok_or_else(|| {
        user_error!("the input '{slot}' of node {node} takes no table of its own")
            .fix("pick an input taking keys, as a Keyframes' `keys`")
    })?;
    match &input.default_rows {
        Some(rows) => AuthoredTable::of_declared(&named, rows),
        None => AuthoredTable::of_declared(&named, &TableRows::default()),
    }
}

/// Makes the UiNode's input `at` hold the table it reads, its declared rows, where it holds none
/// yet: what a first edit of it does, in its undo entry. Nothing for any other table. Its rows
/// keep the ids they are read under before ([`table_at_or_declared`]): a widget knows a key by
/// its id, the same across the edit making its UiNode hold it.
fn hold_table(ctx: &mut CommandContext, at: &TableAt) -> Result<()> {
    let TableAt::NodeInput { node, slot } = at else {
        return Ok(());
    };
    if ctx.document.authored_table(at).is_some() {
        return Ok(());
    }
    let table = declared_table(ctx.document, *node, slot)?;
    ctx.apply(Edit::AddNodeTable {
        node: *node,
        slot: slot.clone(),
        table,
    })
}

/// The column of the table at `at` whose member is `column`.
fn column_of(document: &Document, at: &TableAt, column: &SlotId) -> Result<Column> {
    let found = table_at_or_declared(document, at)?
        .columns_by_slot_id()
        .remove(column)
        .cloned();
    found.ok_or_else(|| {
        user_error!("{at} has no column `{column}`")
            .fix("pick one of its columns: someone may have removed this one")
    })
}

/// The id of the row `row` of the table at `at`: once a UiNode's input holds its table
/// ([`hold_table`]), the one it holds.
fn row_id(document: &Document, at: &TableAt, row: RowAt) -> Result<RowId> {
    let table = table_at_or_declared(document, at)?;
    let found = match row {
        RowAt::Index(index) => table.rows.get(index),
        RowAt::Id(id) => table.rows.iter().find(|row| row.id == id),
    };
    found.map(|row| row.id).ok_or_else(|| {
        user_error!("{at} has {} rows, none {row}", table.rows.len())
            .fix("pick one of its rows: someone may have removed this one")
    })
}

/// Available while `scene` (the table shown when left out) is an authored
/// table.
fn require_table(ctx: &CommandContext, scene: Option<SceneId>) -> Availability {
    Availability::from(&scene_or_shown(ctx, scene).and_then(|scene| table_of(ctx.document, scene)))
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
        return Availability::unavailable(format!(
            "the rows of table {scene} are editable already"
        ));
    }
    Availability::from(&csv_table_of(ctx.document, scene))
}

/// Available while `at` is an authored table with a column `column`.
fn require_column(ctx: &CommandContext, at: &TableAt, column: &SlotId) -> Availability {
    Availability::from(&column_of(ctx.document, at, column))
}

/// Available while `at` is an authored table with a row `row`.
fn require_row(ctx: &CommandContext, at: &TableAt, row: RowAt) -> Availability {
    Availability::from(&row_id(ctx.document, at, row))
}

/// Available while a column can be declared as `value_type` ([`COLUMN_VALUE_TYPES`]),
/// with alpha `alpha`, which only a colour has.
fn require_column_type(value_type: ValueType, alpha: Option<ColumnAlpha>) -> Availability {
    if !COLUMN_VALUE_TYPES.contains(&value_type) {
        return Availability::unavailable(format!(
            "a column cannot be declared as {value_type:?}: declare it as one of {COLUMN_VALUE_TYPES:?}"
        ));
    }
    if alpha.is_some() && ColumnAlpha::for_value_type(value_type, alpha).is_none() {
        return Availability::unavailable(format!(
            "a column of {value_type:?} has no alpha: leave `alpha` out"
        ));
    }
    Availability::from(&column_type(value_type, alpha).column_encoding())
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
