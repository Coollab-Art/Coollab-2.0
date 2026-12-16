use super::{
    ALPHA, COLUMN_ORDER, COLUMNS, KIND, NAME, ORIGIN, ROLE, ROW_ORDER, ROWS, SCENES, SOURCE,
    SceneFields, SourceFields, TABLE_SCENE, TABLES, VALUE_TYPE, child_list, child_map, from_loro,
    StoredAt, new_scene, nodes, scene, to_loro, write_fields,
};
use crate::document::{Origin, SceneId, TableAt};
use loro::{LoroDoc, LoroMap, LoroMovableList, LoroValue, ValueOrContainer};
use runtime::ColumnId;
use scene_format::EntryMetadata;
use serde::{Deserialize, Serialize};
use slots::{Role, SlotPath, ValueType};
use std::collections::BTreeMap;
use table::{AuthoredTable, Column, ColumnAlpha, Row, RowId};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// The fields of a column [`set_column`] writes, each on its own, which an
/// undo keeps a teammate's change to.
pub(super) const COLUMN_FIELDS: [&str; 4] = [NAME, VALUE_TYPE, ALPHA, ROLE];

/// A column of an authored table, as its map holds it: its id is its key.
#[derive(Serialize, Deserialize)]
pub(super) struct ColumnFields {
    name: String,
    value_type: ValueType,
    /// A colour's: a column written without one reads as opaque.
    alpha: Option<ColumnAlpha>,
    role: Option<Role>,
    creation_rank: u64,
}

impl ColumnFields {
    fn of(column: &Column) -> Self {
        Self {
            name: column.name.clone(),
            value_type: column.value_type,
            alpha: column.alpha,
            role: column.role.clone(),
            creation_rank: column.creation_rank,
        }
    }
}

/// An authored table as its map holds it: a table scene's ([`SourceFields::Table`]), or the one a
/// UiNode holds for one of its inputs ([`insert_node_table`]).
#[derive(Deserialize)]
pub(super) struct TableFields {
    columns: BTreeMap<String, ColumnFields>,
    column_order: Vec<String>,
    rows: BTreeMap<String, BTreeMap<String, String>>,
    row_order: Vec<String>,
}

impl TableFields {
    /// The columns and rows in their order. One no order lists - which no edit leaves - still
    /// shows, last, rather than being lost.
    pub(super) fn read(self) -> Result<AuthoredTable> {
        let TableFields {
            mut columns,
            column_order,
            mut rows,
            row_order,
        } = self;
        let mut ordered_columns: Vec<(String, ColumnFields)> = column_order
            .iter()
            .filter_map(|key| Some((key.clone(), columns.remove(key)?)))
            .collect();
        ordered_columns.extend(columns);
        let mut ordered_rows: Vec<(String, BTreeMap<String, String>)> = row_order
            .iter()
            .filter_map(|key| Some((key.clone(), rows.remove(key)?)))
            .collect();
        ordered_rows.extend(rows);
        Ok(AuthoredTable {
            columns: ordered_columns
                .into_iter()
                .map(|(key, fields)| {
                    Ok(Column {
                        id: key.parse()?,
                        name: fields.name,
                        value_type: fields.value_type,
                        alpha: fields.alpha,
                        role: fields.role,
                        creation_rank: fields.creation_rank,
                    })
                })
                .collect::<Result<_>>()?,
            rows: ordered_rows
                .into_iter()
                .map(|(key, cells)| {
                    Ok(Row {
                        id: key.parse()?,
                        cells: cells
                            .into_iter()
                            .map(|(column, text)| Ok((column.parse()?, text)))
                            .collect::<Result<_>>()?,
                    })
                })
                .collect::<Result<_>>()?,
        })
    }
}

/// An authored table: its UiNodes name it.
pub(in crate::document) fn insert_table_scene(
    doc: &LoroDoc,
    id: SceneId,
    name: &str,
    metadata: &EntryMetadata,
    origin: Option<&Origin>,
    table: &AuthoredTable,
) -> Result<()> {
    let scene = new_scene(doc, id, name, metadata)?;
    scene
        .insert(ORIGIN, to_loro(&origin)?)
        .internal_context("could not write a scene")?;
    write_table(&scene, table)
}

/// The scene at `id`, a table read from a CSV, holds `table` from now on:
/// its name, folder, metadata and origin kept.
pub(in crate::document) fn convert_to_authored_table(
    doc: &LoroDoc,
    id: SceneId,
    table: &AuthoredTable,
) -> Result<()> {
    write_table(&scene(doc, id)?, table)
}

fn write_table(scene: &LoroMap, table: &AuthoredTable) -> Result<()> {
    let context = "could not write a table";
    scene.insert(KIND, TABLE_SCENE).internal_context(context)?;
    scene.delete(SOURCE).internal_context(context)?;
    write_table_parts(scene, table)
}

/// The table what is stored `at` in the scene `scene` holds for its input `slot` while nothing is
/// wired into it, holding `table` from now on.
pub(in crate::document) fn insert_node_table(
    doc: &LoroDoc,
    scene: SceneId,
    at: &StoredAt,
    slot: &SlotPath,
    table: &AuthoredTable,
) -> Result<()> {
    let map = node_tables(doc, scene, at)?
        .insert_container(&slot.to_string(), LoroMap::new())
        .internal_context("could not write a node's table")?;
    write_table_parts(&map, table)
}

/// The map of the tables what is stored `at` in the scene `scene` holds, by input.
fn node_tables(doc: &LoroDoc, scene: SceneId, at: &StoredAt) -> Result<LoroMap> {
    child_map(&nodes::node(doc, scene, at)?, TABLES)
        .with_internal_context(|| format!("{} in the document holds no tables", at.root))
}

/// Its columns and rows, each in its order, into `map`.
fn write_table_parts(map: &LoroMap, table: &AuthoredTable) -> Result<()> {
    let context = "could not write a table";
    let columns = map
        .insert_container(COLUMNS, LoroMap::new())
        .internal_context(context)?;
    let column_order = map
        .insert_container(COLUMN_ORDER, LoroMovableList::new())
        .internal_context(context)?;
    for (at, column) in table.columns.iter().enumerate() {
        insert_column(&columns, &column_order, column, at)?;
    }
    let rows = map
        .insert_container(ROWS, LoroMap::new())
        .internal_context(context)?;
    let row_order = map
        .insert_container(ROW_ORDER, LoroMovableList::new())
        .internal_context(context)?;
    for (at, row) in table.rows.iter().enumerate() {
        insert_row_in(&rows, &row_order, row, at)?;
    }
    Ok(())
}

fn insert_column(
    columns: &LoroMap,
    order: &LoroMovableList,
    column: &Column,
    at: usize,
) -> Result<()> {
    let key = column.id.to_string();
    let map = columns
        .insert_container(&key, LoroMap::new())
        .internal_context("could not add a column")?;
    write_fields(&map, &ColumnFields::of(column))?;
    order
        .insert(at, key)
        .internal_context("could not add a column")
}

/// Its cells, each under its own key, so two people writing two cells of
/// the row both keep theirs.
fn insert_row_in(rows: &LoroMap, order: &LoroMovableList, row: &Row, at: usize) -> Result<()> {
    let key = row.id.to_string();
    let cells = rows
        .insert_container(&key, LoroMap::new())
        .internal_context("could not add a row")?;
    for (column, text) in &row.cells {
        cells
            .insert(&column.to_string(), text.as_str())
            .internal_context("could not add a row")?;
    }
    order
        .insert(at, key)
        .internal_context("could not add a row")
}

/// `column` at `at` among the columns of the table `scene`.
pub(in crate::document) fn add_column(
    doc: &LoroDoc,
    scene: SceneId,
    column: &Column,
    at: usize,
) -> Result<()> {
    let (columns, order) =
        table_map(doc, scene, &TableAt::Scene(scene), None)?.part(COLUMNS, COLUMN_ORDER)?;
    insert_column(&columns, &order, column, at)
}

/// The name, ValueType, alpha and role of `column`, each its own field, so two
/// people changing two of them both keep theirs.
pub(in crate::document) fn set_column(
    doc: &LoroDoc,
    scene: SceneId,
    column: &Column,
) -> Result<()> {
    let (columns, _) =
        table_map(doc, scene, &TableAt::Scene(scene), None)?.part(COLUMNS, COLUMN_ORDER)?;
    let map = child_map(&columns, &column.id.to_string())
        .with_internal_context(|| format!("column {} is not in table {scene}", column.id))?;
    let values: [LoroValue; 4] = [
        column.name.as_str().into(),
        to_loro(&column.value_type)?,
        to_loro(&column.alpha)?,
        to_loro(&column.role)?,
    ];
    for (field, value) in COLUMN_FIELDS.into_iter().zip(values) {
        map.insert(field, value)
            .internal_context("could not write a column")?;
    }
    Ok(())
}

/// The column `column`, its cells left in the rows, ignored, for an undo to
/// find.
pub(in crate::document) fn remove_column(
    doc: &LoroDoc,
    scene: SceneId,
    column: ColumnId,
) -> Result<()> {
    let (columns, order) =
        table_map(doc, scene, &TableAt::Scene(scene), None)?.part(COLUMNS, COLUMN_ORDER)?;
    let key = column.to_string();
    columns
        .delete(&key)
        .internal_context("could not remove a column")?;
    remove_from_order(&order, &key)
}

/// `row` inserted at `index` in `table`.
pub(in crate::document) fn insert_row(table: &TableMap, row: &Row, index: usize) -> Result<()> {
    let (rows, order) = table.part(ROWS, ROW_ORDER)?;
    insert_row_in(&rows, &order, row, index)
}

pub(in crate::document) fn remove_row(table: &TableMap, row: RowId) -> Result<()> {
    let (rows, order) = table.part(ROWS, ROW_ORDER)?;
    let key = row.to_string();
    rows.delete(&key)
        .internal_context("could not remove a row")?;
    remove_from_order(&order, &key)
}

/// One cell, as text; `None` puts it back to its column's start.
pub(in crate::document) fn set_cell(
    table: &TableMap,
    row: RowId,
    column: ColumnId,
    text: Option<&str>,
) -> Result<()> {
    let (rows, _) = table.part(ROWS, ROW_ORDER)?;
    let cells = child_map(&rows, &row.to_string())
        .with_internal_context(|| format!("row {row} is not in {}", table.at))?;
    let key = column.to_string();
    match text {
        Some(text) => cells.insert(&key, text),
        None => cells.delete(&key),
    }
    .internal_context("could not write a cell")
}

/// The map of an authored table in the document ([`table_map`]).
pub(in crate::document) struct TableMap<'a> {
    map: LoroMap,
    at: &'a TableAt,
}

/// The map of the table `at`, in the scene `scene`: one a UiNode holds, stored at `holder`.
pub(in crate::document) fn table_map<'a>(
    doc: &LoroDoc,
    scene: SceneId,
    at: &'a TableAt,
    holder: Option<&StoredAt>,
) -> Result<TableMap<'a>> {
    let map = match (at, holder) {
        (TableAt::Scene(_), _) => self::scene(doc, scene)?,
        (TableAt::NodeInput { node, slot }, Some(holder)) => {
            child_map(&node_tables(doc, scene, holder)?, &slot.to_string())
                .with_internal_context(|| format!("node {node} holds no table for '{slot}'"))?
        }
        (TableAt::NodeInput { .. }, None) => {
            return Err(internal_error!("writing to {at}, not knowing where its node is"));
        }
    };
    Ok(TableMap { map, at })
}

impl TableMap<'_> {
    /// Its map `map`, and the list `order` ordering it.
    fn part(&self, map: &str, order: &str) -> Result<(LoroMap, LoroMovableList)> {
        let not_a_table = || format!("{} in the document is not a table", self.at);
        let part = child_map(&self.map, map).with_internal_context(not_a_table)?;
        let order = child_list(&self.map, order).with_internal_context(not_a_table)?;
        Ok((part, order))
    }
}

fn remove_from_order(order: &LoroMovableList, key: &str) -> Result<()> {
    let wanted = LoroValue::from(key);
    let position = (0..order.len())
        .find(|&index| {
            matches!(order.get(index), Some(ValueOrContainer::Value(value)) if value == wanted)
        })
        .with_internal_context(|| format!("'{key}' is not in its table's order"))?;
    order
        .delete(position, 1)
        .internal_context("could not reorder a table")
}

/// The table `scene` as `scenes` reads it: `None` once it is not there, or
/// not a table.
pub(in crate::document) fn read_table(
    doc: &LoroDoc,
    scene: SceneId,
) -> Result<Option<AuthoredTable>> {
    let Some(map) = child_map(&doc.get_map(SCENES), &scene.to_string()) else {
        return Ok(None);
    };
    match from_loro::<SceneFields>(map.get_deep_value())?.source {
        SourceFields::Table(table) => Ok(Some(table.read()?)),
        SourceFields::Graph { .. }
        | SourceFields::Switcher(_)
        | SourceFields::Particles { .. }
        | SourceFields::File { .. }
        | SourceFields::Unread => Ok(None),
    }
}
