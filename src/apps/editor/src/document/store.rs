//! How the document is laid out in its `LoroDoc`: a map of scenes keyed by
//! id, each holding its name, its place among the others, and - created with
//! the scene, so two peers' first UiNodes in it can't overwrite each other - a
//! map of UiNodes keyed by id and a map of wires keyed by the input they plug
//! into, which holds one. A wire is a map of its source - a UiNode and its
//! output, each its own key - and, created with it, a map of the conversion
//! chosen on it, a key per part, so a peer changing its source and another
//! its conversion both keep theirs; one written before conversions existed
//! is a plain value of its source, made a map once edited. A UiNode is a map
//! of what was authored, its position and, created with it, a map of its pin
//! values and one of its split pins, keyed by `PinAddress::key`. A format
//! scene holds its source, with its files located at assets, as one value,
//! which an update replaces whole. An authored table holds a map of its
//! columns keyed by id - each a map of its name, kind, alpha, role and rank -
//! with a movable list of their ids for their order, and a map of its rows
//! keyed by id - each a map of its cells keyed by column id, as text - with
//! a movable list for their order: a cell edit sets one key, so two people
//! editing one table merge, and a removed column leaves its cells behind,
//! ignored, for an undo to find. Each scene is contained: it is exported,
//! deleted and undone as one subtree. Next to the scenes, a map of
//! the assets - the files they use - keyed by id, one of the sessions that
//! wrote to the document - who each is - keyed by session, one of who misses
//! which linked file, keyed by `<asset>/<machine>` so each machine writes
//! keys of its own. See
//! `207-Project Document and Sync.md`, `208-Project Assets.md`,
//! `211-Scenes and Library Copies.md` and
//! `257-Authored Tables in the Document.md`.

use super::{
    Asset, AssetId, AuthoredNode, Field, NodeId, Origin, Person, PinAddress, SceneId,
    SceneInProject, SceneSource,
};
use coollab_scenes::FormatSource;
use egui::Pos2;
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use loro::{
    Container, Frontiers, Index, LoroDoc, LoroMap, LoroMovableList, LoroValue, PeerID,
    ValueOrContainer,
};
use runtime::ColumnId;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use slots::prelude::Value;
use slots::{Conversion, Role, TypeKind};
use std::collections::{BTreeMap, BTreeSet};
use table::{AuthoredTable, Column, Row, RowId};
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

const SCENES: &str = "scenes";
const NAME: &str = "name";
const ORDER: &str = "order";
const KIND: &str = "kind";
const GRAPH: &str = "graph";
/// The kind of a format scene, stored as `file`, which documents already
/// hold.
const FILE_SCENE: &str = "file";
const SOURCE: &str = "source";
const ORIGIN: &str = "origin";
const NODES: &str = "nodes";
const WIRES: &str = "wires";
const AUTHORED: &str = "authored";
const POS: &str = "pos";
const PIN_VALUES: &str = "pin_values";
const SPLIT_PINS: &str = "split_pins";
const ASSETS: &str = "assets";
const SESSIONS: &str = "sessions";
const MISSING: &str = "missing";
const FILE: &str = "file";
const COPY_FROM: &str = "copy_from";
const REVISION: &str = "revision";
const CONTENT_HASH: &str = "content_hash";
const TAGS: &str = "tags";
const FOLLOWS_ORIGIN: &str = "follows_origin";
/// The kind of an authored table.
const TABLE_SCENE: &str = "table";
const COLUMNS: &str = "columns";
const COLUMN_ORDER: &str = "column_order";
const ROWS: &str = "rows";
const ROW_ORDER: &str = "row_order";
const ROLE: &str = "role";
const WITH_ALPHA: &str = "with_alpha";
/// The fields of a column [`set_column`] writes, each on its own, which an
/// undo keeps a teammate's change to.
const COLUMN_FIELDS: [&str; 4] = [NAME, KIND, WITH_ALPHA, ROLE];
/// Where a wire comes from: a UiNode, and its output.
const WIRE_NODE: &str = "node";
const WIRE_OUTPUT: &str = "output";
const CONVERSION: &str = "conversion";

/// A scene as the document holds it, a graph's UiNodes unparsed: comparing one
/// with what was projected last tells whether it changed, without parsing
/// it.
pub(super) type StoredScene = SceneInProject<StoredGraph>;

pub(super) struct StoredGraph {
    /// Where it sits among the graphs: they are listed by increasing order.
    pub order: f64,
    pub nodes: BTreeMap<NodeId, serde_json::Value>,
    /// Those whose UiNodes are gone included, for the caller to leave out.
    pub wires: BTreeSet<Wire<NodeId>>,
    /// The conversion chosen on each wire that has one, by its input.
    pub conversions: BTreeMap<InPin<NodeId>, Conversion>,
}

/// A scene's fields, as the Loro map holds them.
#[derive(Deserialize)]
struct SceneFields {
    name: String,
    #[serde(default)]
    tags: BTreeMap<String, bool>,
    #[serde(default)]
    follows_origin: bool,
    #[serde(default)]
    origin: Option<Origin>,
    #[serde(flatten)]
    source: SourceFields,
}

/// The fields of each kind, told apart by `kind`.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SourceFields {
    Graph {
        #[serde(default)]
        order: f64,
        #[serde(default)]
        nodes: BTreeMap<String, serde_json::Value>,
        #[serde(default)]
        wires: BTreeMap<String, WireFields>,
    },
    File {
        source: FormatSource<AssetId>,
    },
    Table {
        #[serde(default)]
        columns: BTreeMap<String, ColumnFields>,
        #[serde(default)]
        column_order: Vec<String>,
        #[serde(default)]
        rows: BTreeMap<String, BTreeMap<String, String>>,
        #[serde(default)]
        row_order: Vec<String>,
    },
    /// A kind this version does not read: opening the project fails, naming
    /// the scene.
    #[serde(other)]
    Unread,
}

/// A UiNode as the document holds it.
#[derive(Deserialize)]
pub(super) struct StoredNode {
    pub authored: AuthoredNode,
    pub pos: Pos2,
    pub pin_values: BTreeMap<InputId, Value>,
    /// By `PinAddress::key`: read with [`Self::split_pins`].
    split_pins: BTreeMap<String, bool>,
}

impl StoredNode {
    pub fn split_pins(&self) -> Result<BTreeSet<PinAddress>> {
        self.split_pins
            .keys()
            .map(|key| PinAddress::from_key(key))
            .collect()
    }
}

/// A wire as its map holds it: where it comes from, and the conversion the
/// user chose on it, each part under its own key - absent at its default.
/// Ids are written as decimal strings: an id is a 64-bit hash, which a Loro
/// integer (signed) can't hold. A wire written before conversions existed is
/// a plain value of its source alone, which reads the same.
#[derive(Deserialize)]
struct WireFields {
    node: String,
    output: String,
    #[serde(default)]
    conversion: Conversion,
}

/// A column of an authored table, as its map holds it: its id is its key.
#[derive(Serialize, Deserialize)]
pub(super) struct ColumnFields {
    name: String,
    kind: TypeKind,
    #[serde(default)]
    with_alpha: bool,
    #[serde(default)]
    role: Option<Role>,
    #[serde(default)]
    creation_rank: u64,
}

impl ColumnFields {
    fn of(column: &Column) -> Self {
        Self {
            name: column.name.clone(),
            kind: column.kind,
            with_alpha: column.with_alpha,
            role: column.role.clone(),
            creation_rank: column.creation_rank,
        }
    }
}

pub(super) fn insert_scene(doc: &LoroDoc, id: SceneId, name: &str, order: f64) -> Result<()> {
    let scene = new_scene(doc, id, name)?;
    scene
        .insert(KIND, GRAPH)
        .and_then(|()| scene.insert(ORDER, order))
        .internal_context("could not write a scene")?;
    for child in [NODES, WIRES] {
        scene
            .insert_container(child, LoroMap::new())
            .internal_context("could not write a scene")?;
    }
    Ok(())
}

/// A format scene: its UiNodes name it.
pub(super) fn insert_format_scene(
    doc: &LoroDoc,
    id: SceneId,
    name: &str,
    origin: Option<&Origin>,
    source: &FormatSource<AssetId>,
) -> Result<()> {
    let scene = new_scene(doc, id, name)?;
    scene
        .insert(KIND, FILE_SCENE)
        .internal_context("could not write a scene")?;
    write_format_scene(&scene, origin, source)
}

/// A scene, its tags made with it, so two peers' first tags on it can't
/// overwrite each other.
fn new_scene(doc: &LoroDoc, id: SceneId, name: &str) -> Result<LoroMap> {
    let scene = doc
        .get_map(SCENES)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a scene to the document")?;
    scene
        .insert(NAME, name)
        .internal_context("could not write a scene")?;
    scene
        .insert_container(TAGS, LoroMap::new())
        .internal_context("could not write a scene")?;
    Ok(scene)
}

pub(super) fn set_follows_origin(doc: &LoroDoc, id: SceneId, follows: bool) -> Result<()> {
    scene(doc, id)?
        .insert(FOLLOWS_ORIGIN, follows)
        .internal_context("could not write whether a scene follows its origin")
}

/// Puts the scene under exactly `tags`.
pub(super) fn set_tags(doc: &LoroDoc, id: SceneId, tags: &BTreeSet<String>) -> Result<()> {
    // A scene from before tags existed has none yet.
    let map = child_map_or_inserted(&scene(doc, id)?, TAGS)?;
    for key in map.keys().map(|key| key.to_string()).collect::<Vec<_>>() {
        if !tags.contains(&key) {
            map.delete(&key).internal_context("could not tag a scene")?;
        }
    }
    for tag in tags {
        map.insert(tag, true)
            .internal_context("could not tag a scene")?;
    }
    Ok(())
}

/// What the scene at `id` holds and where it came from replaced: the newer
/// version of its origin. An authored table it was becomes a format scene
/// again, its cells gone with its edits.
pub(super) fn update_format_scene(
    doc: &LoroDoc,
    id: SceneId,
    origin: Option<&Origin>,
    source: &FormatSource<AssetId>,
) -> Result<()> {
    let scene = scene(doc, id)?;
    scene
        .insert(KIND, FILE_SCENE)
        .internal_context("could not write a scene")?;
    for table_part in [COLUMNS, COLUMN_ORDER, ROWS, ROW_ORDER] {
        scene
            .delete(table_part)
            .internal_context("could not write a scene")?;
    }
    write_format_scene(&scene, origin, source)
}

/// An authored table: its UiNodes name it.
pub(super) fn insert_table_scene(
    doc: &LoroDoc,
    id: SceneId,
    name: &str,
    origin: Option<&Origin>,
    table: &AuthoredTable,
) -> Result<()> {
    let scene = new_scene(doc, id, name)?;
    scene
        .insert(ORIGIN, to_loro(&origin)?)
        .internal_context("could not write a scene")?;
    write_table(&scene, table)
}

/// The scene at `id`, a table read from a CSV, holds `table` from now on:
/// its name, tags and origin kept.
pub(super) fn convert_to_authored_table(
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
    let columns = scene
        .insert_container(COLUMNS, LoroMap::new())
        .internal_context(context)?;
    let column_order = scene
        .insert_container(COLUMN_ORDER, LoroMovableList::new())
        .internal_context(context)?;
    for (at, column) in table.columns.iter().enumerate() {
        insert_column(&columns, &column_order, column, at)?;
    }
    let rows = scene
        .insert_container(ROWS, LoroMap::new())
        .internal_context(context)?;
    let row_order = scene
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
pub(super) fn add_column(doc: &LoroDoc, scene: SceneId, column: &Column, at: usize) -> Result<()> {
    let (columns, order) = table_part(doc, scene, COLUMNS, COLUMN_ORDER)?;
    insert_column(&columns, &order, column, at)
}

/// The name, kind, alpha and role of `column`, each its own field, so two
/// people changing two of them both keep theirs.
pub(super) fn set_column(doc: &LoroDoc, scene: SceneId, column: &Column) -> Result<()> {
    let (columns, _) = table_part(doc, scene, COLUMNS, COLUMN_ORDER)?;
    let map = child_map(&columns, &column.id.to_string())
        .with_internal_context(|| format!("column {} is not in table {scene}", column.id))?;
    let values: [LoroValue; 4] = [
        column.name.as_str().into(),
        to_loro(&column.kind)?,
        column.with_alpha.into(),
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
pub(super) fn remove_column(doc: &LoroDoc, scene: SceneId, column: ColumnId) -> Result<()> {
    let (columns, order) = table_part(doc, scene, COLUMNS, COLUMN_ORDER)?;
    let key = column.to_string();
    columns
        .delete(&key)
        .internal_context("could not remove a column")?;
    remove_from_order(&order, &key)
}

pub(super) fn insert_row(doc: &LoroDoc, scene: SceneId, row: &Row, at: usize) -> Result<()> {
    let (rows, order) = table_part(doc, scene, ROWS, ROW_ORDER)?;
    insert_row_in(&rows, &order, row, at)
}

pub(super) fn remove_row(doc: &LoroDoc, scene: SceneId, row: RowId) -> Result<()> {
    let (rows, order) = table_part(doc, scene, ROWS, ROW_ORDER)?;
    let key = row.to_string();
    rows.delete(&key)
        .internal_context("could not remove a row")?;
    remove_from_order(&order, &key)
}

/// One cell, as text; `None` puts it back to its column's start.
pub(super) fn set_cell(
    doc: &LoroDoc,
    scene: SceneId,
    row: RowId,
    column: ColumnId,
    text: Option<&str>,
) -> Result<()> {
    let (rows, _) = table_part(doc, scene, ROWS, ROW_ORDER)?;
    let cells = child_map(&rows, &row.to_string())
        .with_internal_context(|| format!("row {row} is not in table {scene}"))?;
    let key = column.to_string();
    match text {
        Some(text) => cells.insert(&key, text),
        None => cells.delete(&key),
    }
    .internal_context("could not write a cell")
}

/// A map of the table `scene` and the list ordering it.
fn table_part(
    doc: &LoroDoc,
    scene: SceneId,
    map: &str,
    order: &str,
) -> Result<(LoroMap, LoroMovableList)> {
    let scene_map = self::scene(doc, scene)?;
    let not_a_table = || format!("scene {scene} in the document is not a table");
    let map = child_map(&scene_map, map).with_internal_context(not_a_table)?;
    let order = child_list(&scene_map, order).with_internal_context(not_a_table)?;
    Ok((map, order))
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
pub(super) fn read_table(doc: &LoroDoc, scene: SceneId) -> Result<Option<AuthoredTable>> {
    let Some(map) = child_map(&doc.get_map(SCENES), &scene.to_string()) else {
        return Ok(None);
    };
    match from_loro::<SceneFields>(map.get_deep_value())?.source {
        SourceFields::Table {
            columns,
            column_order,
            rows,
            row_order,
        } => Ok(Some(authored_table(
            columns,
            &column_order,
            rows,
            &row_order,
        )?)),
        SourceFields::Graph { .. } | SourceFields::File { .. } | SourceFields::Unread => Ok(None),
    }
}

/// The columns and rows in their order. One no order lists - which no edit
/// leaves - still shows, last, rather than being lost.
fn authored_table(
    mut columns: BTreeMap<String, ColumnFields>,
    column_order: &[String],
    mut rows: BTreeMap<String, BTreeMap<String, String>>,
    row_order: &[String],
) -> Result<AuthoredTable> {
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
                    kind: fields.kind,
                    with_alpha: fields.with_alpha,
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

fn write_format_scene(
    scene: &LoroMap,
    origin: Option<&Origin>,
    source: &FormatSource<AssetId>,
) -> Result<()> {
    scene
        .insert(ORIGIN, to_loro(&origin)?)
        .internal_context("could not write a scene")?;
    scene
        .insert(SOURCE, to_loro(source)?)
        .internal_context("could not write a scene")
}

pub(super) fn insert_asset(doc: &LoroDoc, id: AssetId, asset: &Asset) -> Result<()> {
    let map = doc
        .get_map(ASSETS)
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add an asset to the document")?;
    write_fields(&map, asset).map(drop)
}

pub(super) fn update_asset(doc: &LoroDoc, id: AssetId, asset: &Asset) -> Result<()> {
    let map = child_map(&doc.get_map(ASSETS), &id.to_string())
        .with_internal_context(|| format!("asset {id} is not in the document"))?;
    write_fields(&map, asset).map(drop)
}

pub(super) fn remove_asset(doc: &LoroDoc, id: AssetId) -> Result<()> {
    doc.get_map(ASSETS)
        .delete(&id.to_string())
        .internal_context("could not remove an asset from the document")
}

/// Each field of `value` under its own key, so two peers changing different
/// ones both keep theirs.
fn write_fields<T: Serialize>(map: &LoroMap, value: &T) -> Result<BTreeSet<String>> {
    let serde_json::Value::Object(fields) =
        serde_json::to_value(value).internal_context("could not serialize for the document")?
    else {
        return Err(internal_error!(
            "a record of the document does not serialize as a map"
        ));
    };
    let mut written = BTreeSet::new();
    for (key, value) in fields {
        map.insert(&key, to_loro(&value)?)
            .internal_context("could not write to the document")?;
        written.insert(key);
    }
    Ok(written)
}

/// Who the session `session` is. Written once per session, by it alone.
pub(super) fn insert_session(doc: &LoroDoc, session: &str, person: &Person) -> Result<()> {
    doc.get_map(SESSIONS)
        .insert(session, to_loro(person)?)
        .internal_context("could not record who the session is")
}

/// Who each session that wrote to the document is.
pub(super) fn sessions(doc: &LoroDoc) -> Result<BTreeMap<String, Person>> {
    from_loro(doc.get_map(SESSIONS).get_deep_value())
}

/// Writes that the person on the machine `machine_id` misses the file of
/// `asset`, or with `None`, that they found it again.
pub(super) fn set_missing(
    doc: &LoroDoc,
    asset: AssetId,
    machine_id: &str,
    person: Option<&str>,
) -> Result<()> {
    let map = doc.get_map(MISSING);
    let key = format!("{asset}/{machine_id}");
    match person {
        Some(person) => map.insert(&key, person),
        None => map.delete(&key),
    }
    .internal_context("could not write who misses a file")
}

/// Who misses which linked file: the persons, by machine, by asset.
pub(super) fn missing(doc: &LoroDoc) -> Result<BTreeMap<AssetId, BTreeMap<String, String>>> {
    let flat: BTreeMap<String, String> = from_loro(doc.get_map(MISSING).get_deep_value())?;
    let mut missing: BTreeMap<AssetId, BTreeMap<String, String>> = BTreeMap::new();
    for (key, person) in flat {
        let (asset, machine_id) = key
            .split_once('/')
            .internal_context("a missing file in the document is not keyed by asset and machine")?;
        missing
            .entry(asset.parse()?)
            .or_default()
            .insert(machine_id.to_owned(), person);
    }
    Ok(missing)
}

/// What the field at `path`, from the document's root, is - as far as the
/// merge review tells fields apart.
pub(super) fn field_at(path: &[Index]) -> Field {
    let keys: Vec<String> = path
        .iter()
        .map(|index| match index {
            Index::Key(key) => key.to_string(),
            Index::Seq(position) => position.to_string(),
            Index::Node(node) => format!("{node:?}"),
        })
        .collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let parsed = match keys.as_slice() {
        [SCENES, scene, NAME] => scene.parse().ok().map(Field::SceneName),
        [SCENES, _, NODES, node, POS] => node.parse().ok().map(Field::NodePosition),
        [SCENES, _, NODES, node, AUTHORED] => node.parse().ok().map(Field::Node),
        [SCENES, _, NODES, node, PIN_VALUES, input] => node
            .parse()
            .ok()
            .zip(input.parse().ok())
            .map(|(node, input)| Field::PinValue(node, InputId(input))),
        [SCENES, _, NODES, node, SPLIT_PINS, key] => node
            .parse()
            .ok()
            .zip(PinAddress::from_key(key).ok())
            .map(|(node, pin)| Field::SplitPin(node, pin)),
        _ => None,
    };
    parsed.unwrap_or_else(|| Field::Other(keys.join("/")))
}

/// Every asset the document holds.
pub(super) fn assets(doc: &LoroDoc) -> Result<BTreeMap<AssetId, Asset>> {
    let assets: BTreeMap<String, Asset> = from_loro(doc.get_map(ASSETS).get_deep_value())?;
    assets
        .into_iter()
        .map(|(id, asset)| Ok((id.parse()?, asset)))
        .collect()
}

pub(super) fn remove_scene(doc: &LoroDoc, id: SceneId) -> Result<()> {
    doc.get_map(SCENES)
        .delete(&id.to_string())
        .internal_context("could not remove a scene from the document")
}

pub(super) fn rename_scene(doc: &LoroDoc, id: SceneId, name: &str) -> Result<()> {
    scene(doc, id)?
        .insert(NAME, name)
        .internal_context("could not rename a scene")
}

pub(super) fn insert_node(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    authored: &AuthoredNode,
    pos: Pos2,
) -> Result<()> {
    let node = scene_child(doc, scene, NODES)?
        .insert_container(&id.to_string(), LoroMap::new())
        .internal_context("could not add a node to the document")?;
    write_authored(&node, authored)?;
    write_pos(&node, pos)?;
    node.insert_container(PIN_VALUES, LoroMap::new())
        .internal_context("could not write a node's pin values")?;
    node.insert_container(SPLIT_PINS, LoroMap::new())
        .internal_context("could not write a node's split pins")?;
    Ok(())
}

pub(super) fn remove_node(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<()> {
    scene_child(doc, scene, NODES)?
        .delete(&id.to_string())
        .internal_context("could not remove a node from the document")
}

pub(super) fn set_pos(doc: &LoroDoc, scene: SceneId, id: NodeId, pos: Pos2) -> Result<()> {
    write_pos(&node(doc, scene, id)?, pos)
}

pub(super) fn set_authored(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    authored: &AuthoredNode,
) -> Result<()> {
    write_authored(&node(doc, scene, id)?, authored)
}

pub(super) fn set_pin_value(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    input: InputId,
    value: Option<&Value>,
) -> Result<()> {
    let values = child_map(&node(doc, scene, id)?, PIN_VALUES)
        .internal_context("a node in the document has no pin values")?;
    write_pin_value(&values, input, value)
}

/// Splits `pin`, or with `split` false, recomposes it.
pub(super) fn set_split(
    doc: &LoroDoc,
    scene: SceneId,
    id: NodeId,
    pin: &PinAddress,
    split: bool,
) -> Result<()> {
    let splits = child_map(&node(doc, scene, id)?, SPLIT_PINS)
        .internal_context("a node in the document has no split pins")?;
    let key = pin.key();
    match split {
        true => splits.insert(&key, true),
        false => splits.delete(&key),
    }
    .internal_context("could not write whether a pin is split")
}

/// A map of its source, and one of its conversion made with it, so two
/// peers' first choices on it can't overwrite each other.
pub(super) fn add_wire(doc: &LoroDoc, scene: SceneId, wire: Wire<NodeId>) -> Result<()> {
    insert_wire_map(
        &scene_child(doc, scene, WIRES)?,
        &wire_key(wire.to),
        wire.from,
    )?;
    Ok(())
}

/// The wire under `key` in `wires` made a map of its source `from`, and an
/// empty one of its conversion.
fn insert_wire_map(wires: &LoroMap, key: &str, from: OutPin<NodeId>) -> Result<LoroMap> {
    let map = wires
        .insert_container(key, LoroMap::new())
        .internal_context("could not write a wire in the document")?;
    write_wire_source(&map, from)?;
    map.insert_container(CONVERSION, LoroMap::new())
        .internal_context("could not write a wire in the document")?;
    Ok(map)
}

/// The wire into `wire.to` comes from `wire.from` from now on: its source
/// changes in place, so a peer's change to its conversion meanwhile holds.
pub(super) fn rewire(doc: &LoroDoc, scene: SceneId, wire: Wire<NodeId>) -> Result<()> {
    write_wire_source(&wire_map_upgrading(doc, scene, wire.to)?, wire.from)
}

/// The conversion chosen on the wire into `to`, each part under its own key
/// so two peers changing two of them both keep theirs; `None` puts every
/// part back to its default.
pub(super) fn set_wire_conversion(
    doc: &LoroDoc,
    scene: SceneId,
    to: InPin<NodeId>,
    conversion: Option<&Conversion>,
) -> Result<()> {
    let map = child_map_or_inserted(&wire_map_upgrading(doc, scene, to)?, CONVERSION)?;
    // A part at its default is left out of the serialized form.
    let written = write_fields(&map, &conversion.copied().unwrap_or_default())?;
    // Only what is there: a delete is an op too, which would win over a
    // peer's concurrent choice of the part.
    let gone: Vec<String> = map
        .keys()
        .map(|part| part.to_string())
        .filter(|part| !written.contains(part))
        .collect();
    for part in gone {
        map.delete(&part)
            .internal_context("could not write a wire's conversion")?;
    }
    Ok(())
}

/// The map under `key` in `parent`, made empty when it has none.
fn child_map_or_inserted(parent: &LoroMap, key: &str) -> Result<LoroMap> {
    match child_map(parent, key) {
        Some(map) => Ok(map),
        None => parent
            .insert_container(key, LoroMap::new())
            .internal_context("could not write a map in the document"),
    }
}

/// The map of the wire into `to`; one stored in the plain form from before
/// conversions existed is made a map first (`265-Wires in the Editor.md`).
// Two peers making the same old wire a map at once keep one of the two
// maps: a change made in the other is lost, which only an old project can
// meet, once per wire.
fn wire_map_upgrading(doc: &LoroDoc, scene: SceneId, to: InPin<NodeId>) -> Result<LoroMap> {
    let wires = scene_child(doc, scene, WIRES)?;
    let key = wire_key(to);
    match wires.get(&key) {
        Some(ValueOrContainer::Container(Container::Map(map))) => Ok(map),
        Some(ValueOrContainer::Value(value)) => {
            let wire = parse_wire(&key, from_loro(value)?)?.0;
            insert_wire_map(&wires, &key, wire.from)
        }
        Some(ValueOrContainer::Container(_)) => {
            Err(internal_error!("wire {key} in the document is not a map"))
        }
        None => Err(internal_error!("no wire goes into {key} in scene {scene}")),
    }
}

fn write_wire_source(map: &LoroMap, from: OutPin<NodeId>) -> Result<()> {
    map.insert(WIRE_NODE, from.node.to_string())
        .and_then(|()| map.insert(WIRE_OUTPUT, from.output.0.to_string()))
        .internal_context("could not write where a wire comes from")
}

pub(super) fn remove_wire(doc: &LoroDoc, scene: SceneId, wire: Wire<NodeId>) -> Result<()> {
    scene_child(doc, scene, WIRES)?
        .delete(&wire_key(wire.to))
        .internal_context("could not remove a wire from the document")
}

/// Every scene the document holds; an error for one of a kind this version
/// does not read.
pub(super) fn scenes(doc: &LoroDoc) -> Result<BTreeMap<SceneId, StoredScene>> {
    let scenes: BTreeMap<String, SceneFields> = from_loro(doc.get_map(SCENES).get_deep_value())?;
    let mut stored = BTreeMap::new();
    for (id, fields) in scenes {
        let source = match fields.source {
            SourceFields::Graph {
                order,
                nodes,
                wires,
            } => {
                let mut stored_wires = BTreeSet::new();
                let mut conversions = BTreeMap::new();
                for (key, fields) in wires {
                    let (wire, conversion) = parse_wire(&key, fields)?;
                    stored_wires.insert(wire);
                    conversions.extend(conversion.map(|conversion| (wire.to, conversion)));
                }
                SceneSource::Graph(StoredGraph {
                    order,
                    nodes: nodes
                        .into_iter()
                        .map(|(id, node)| Ok((id.parse()?, node)))
                        .collect::<Result<_>>()?,
                    wires: stored_wires,
                    conversions,
                })
            }
            SourceFields::File { source } => SceneSource::Format(source),
            SourceFields::Table {
                columns,
                column_order,
                rows,
                row_order,
            } => SceneSource::AuthoredTable(authored_table(
                columns,
                &column_order,
                rows,
                &row_order,
            )?),
            SourceFields::Unread => {
                return Err(user_error!(
                    "the scene '{}' was saved by another version of Coollab, and this one cannot read it",
                    fields.name
                )
                .fix("open the project with the version of Coollab that saved it, remove the scene there, and add it again here"));
            }
        };
        let scene = SceneInProject {
            name: fields.name,
            tags: fields.tags.into_keys().collect(),
            follows_origin: fields.follows_origin,
            origin: fields.origin,
            source,
        };
        stored.insert(id.parse()?, scene);
    }
    Ok(stored)
}

/// The UiNode `node` of the graph scene `scene`, as `scenes` reads it: `None`
/// once it is not there.
pub(super) fn node_read(
    doc: &LoroDoc,
    scene: SceneId,
    node: NodeId,
) -> Result<Option<serde_json::Value>> {
    match scene_child(doc, scene, NODES)?.get(&node.to_string()) {
        Some(ValueOrContainer::Container(Container::Map(map))) => {
            Ok(Some(from_loro(map.get_deep_value())?))
        }
        Some(_) => Err(internal_error!("node {node} in the document is not a map")),
        None => Ok(None),
    }
}

/// The wire into `to` of the graph scene `scene`, and the conversion chosen
/// on it; `None` once it is not there.
pub(super) fn wire_read(
    doc: &LoroDoc,
    scene: SceneId,
    to: InPin<NodeId>,
) -> Result<Option<(Wire<NodeId>, Option<Conversion>)>> {
    let key = wire_key(to);
    let fields = match scene_child(doc, scene, WIRES)?.get(&key) {
        Some(ValueOrContainer::Value(value)) => from_loro(value)?,
        Some(ValueOrContainer::Container(Container::Map(map))) => from_loro(map.get_deep_value())?,
        Some(ValueOrContainer::Container(_)) => {
            return Err(internal_error!("wire {key} in the document is not a map"));
        }
        None => return Ok(None),
    };
    Ok(Some(parse_wire(&key, fields)?))
}

/// The input a wire key names: what replaces or removes the wire into it.
pub(super) fn wire_key_input(key: &str) -> Result<InPin<NodeId>> {
    let (to_node, input) = key
        .split_once('/')
        .internal_context("a wire in the document is not keyed by its input")?;
    Ok(InPin {
        node: to_node.parse()?,
        input: InputId(parse_id(input)?),
    })
}

pub(super) fn parse_node(node: serde_json::Value) -> Result<StoredNode> {
    serde_json::from_value(node).internal_context("a node in the document is malformed")
}

/// The wire `fields` holds, and its conversion unless every part is at its
/// default.
fn parse_wire(key: &str, fields: WireFields) -> Result<(Wire<NodeId>, Option<Conversion>)> {
    let wire = Wire {
        from: OutPin {
            node: fields.node.parse()?,
            output: OutputId(parse_id(&fields.output)?),
        },
        to: wire_key_input(key)?,
    };
    let conversion = (fields.conversion != Conversion::default()).then_some(fields.conversion);
    Ok((wire, conversion))
}

/// After an undo: puts back every field the undo changed although another
/// peer was the last to write it before - an undo reverts my own work, never
/// a teammate's newer one. Loro's undo alone writes my old value over it.
/// See `209-Undo Scope and Drag Preview.md`.
pub(super) fn keep_others_changes(doc: &LoroDoc, before: &Frontiers) -> Result<()> {
    let old = doc
        .fork_at(before)
        .internal_context("could not read the document as it was before the undo")?;
    let me = doc.peer_id();
    // A scene or a UiNode the undo deleted loses a teammate's changes to it
    // with it: accepted, see `209-Undo Scope and Drag Preview.md`.
    for (old_scene, scene) in common_children(&old.get_map(SCENES), &doc.get_map(SCENES)) {
        for field in [NAME, ORDER, SOURCE, ORIGIN, FOLLOWS_ORIGIN] {
            keep_other_change(&old_scene, &scene, field, me)?;
        }
        if let (Some(old_nodes), Some(nodes)) =
            (child_map(&old_scene, NODES), child_map(&scene, NODES))
        {
            for (old_node, node) in common_children(&old_nodes, &nodes) {
                for field in [AUTHORED, POS] {
                    keep_other_change(&old_node, &node, field, me)?;
                }
                for child in [PIN_VALUES, SPLIT_PINS] {
                    if let (Some(old_child), Some(child)) =
                        (child_map(&old_node, child), child_map(&node, child))
                    {
                        keep_other_changes_in(&old_child, &child, me)?;
                    }
                }
            }
        }
        for child in [WIRES, TAGS] {
            if let (Some(old_child), Some(child)) =
                (child_map(&old_scene, child), child_map(&scene, child))
            {
                keep_other_changes_in(&old_child, &child, me)?;
            }
        }
        // A wire's source and each part of its conversion, field by field.
        if let (Some(old_wires), Some(wires)) =
            (child_map(&old_scene, WIRES), child_map(&scene, WIRES))
        {
            for (old_wire, wire) in common_children(&old_wires, &wires) {
                for field in [WIRE_NODE, WIRE_OUTPUT] {
                    keep_other_change(&old_wire, &wire, field, me)?;
                }
                if let (Some(old_conversion), Some(conversion)) = (
                    child_map(&old_wire, CONVERSION),
                    child_map(&wire, CONVERSION),
                ) {
                    keep_other_changes_in(&old_conversion, &conversion, me)?;
                }
            }
        }
        // A table's orders are lists: a teammate's move or insert the undo
        // reverts is not put back, as a deleted UiNode is not.
        if let (Some(old_columns), Some(columns)) =
            (child_map(&old_scene, COLUMNS), child_map(&scene, COLUMNS))
        {
            for (old_column, column) in common_children(&old_columns, &columns) {
                for field in COLUMN_FIELDS {
                    keep_other_change(&old_column, &column, field, me)?;
                }
            }
        }
        if let (Some(old_rows), Some(rows)) = (child_map(&old_scene, ROWS), child_map(&scene, ROWS))
        {
            for (old_cells, cells) in common_children(&old_rows, &rows) {
                keep_other_changes_in(&old_cells, &cells, me)?;
            }
        }
    }
    for (old_asset, asset) in common_children(&old.get_map(ASSETS), &doc.get_map(ASSETS)) {
        for field in [FILE, COPY_FROM, CONTENT_HASH, REVISION] {
            keep_other_change(&old_asset, &asset, field, me)?;
        }
    }
    Ok(())
}

/// The child maps `old` and `map` both hold under one key, side by side.
fn common_children(old: &LoroMap, map: &LoroMap) -> Vec<(LoroMap, LoroMap)> {
    old.keys()
        .filter_map(|key| Some((child_map(old, &key)?, child_map(map, &key)?)))
        .collect()
}

fn keep_other_changes_in(old: &LoroMap, map: &LoroMap, me: PeerID) -> Result<()> {
    let keys: BTreeSet<String> = old
        .keys()
        .chain(map.keys())
        .map(|key| key.to_string())
        .collect();
    for key in keys {
        keep_other_change(old, map, &key, me)?;
    }
    Ok(())
}

fn keep_other_change(old: &LoroMap, map: &LoroMap, key: &str, me: PeerID) -> Result<()> {
    if old.get_last_editor(key).is_none_or(|editor| editor == me) {
        return Ok(());
    }
    let value_of = |entry: Option<ValueOrContainer>| match entry {
        Some(ValueOrContainer::Value(value)) => Some(value),
        _ => None,
    };
    let old_value = value_of(old.get(key));
    if old_value == value_of(map.get(key)) {
        return Ok(());
    }
    match old_value {
        Some(value) => map.insert(key, value),
        None => map.delete(key),
    }
    .internal_context("could not keep a teammate's change through an undo")
}

fn scene(doc: &LoroDoc, id: SceneId) -> Result<LoroMap> {
    child_map(&doc.get_map(SCENES), &id.to_string())
        .with_internal_context(|| format!("scene {id} is not in the document"))
}

fn scene_child(doc: &LoroDoc, id: SceneId, child: &str) -> Result<LoroMap> {
    child_map(&scene(doc, id)?, child)
        .with_internal_context(|| format!("scene {id} in the document has no {child}"))
}

fn node(doc: &LoroDoc, scene: SceneId, id: NodeId) -> Result<LoroMap> {
    child_map(&scene_child(doc, scene, NODES)?, &id.to_string())
        .with_internal_context(|| format!("node {id} is not in scene {scene}"))
}

fn child_map(map: &LoroMap, key: &str) -> Option<LoroMap> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::Map(child)) => Some(child),
        _ => None,
    }
}

fn child_list(map: &LoroMap, key: &str) -> Option<LoroMovableList> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::MovableList(child)) => Some(child),
        _ => None,
    }
}

fn wire_key(to: InPin<NodeId>) -> String {
    format!("{}/{}", to.node, to.input.0)
}

fn parse_id(id: &str) -> Result<u64> {
    id.parse()
        .with_internal_context(|| format!("'{id}' in the document is not an id"))
}

fn write_authored(node: &LoroMap, authored: &AuthoredNode) -> Result<()> {
    node.insert(AUTHORED, to_loro(authored)?)
        .internal_context("could not write a node")
}

fn write_pos(node: &LoroMap, pos: Pos2) -> Result<()> {
    node.insert(POS, to_loro(&pos)?)
        .internal_context("could not write a node's position")
}

/// `None` puts the pin back to its default.
fn write_pin_value(values: &LoroMap, input: InputId, value: Option<&Value>) -> Result<()> {
    let key = input.0.to_string();
    match value {
        Some(value) => values.insert(&key, to_loro(value)?),
        None => values.delete(&key),
    }
    .internal_context("could not write a pin value")
}

/// A typed value as a Loro value, through JSON: `LoroValue`'s human-readable
/// serde form is plain JSON.
fn to_loro<T: Serialize>(value: &T) -> Result<LoroValue> {
    let json =
        serde_json::to_value(value).internal_context("could not serialize for the document")?;
    serde_json::from_value(json).internal_context("could not convert for the document")
}

pub(super) fn from_loro<T: DeserializeOwned>(value: LoroValue) -> Result<T> {
    let json = serde_json::to_value(value).internal_context("could not read the document")?;
    serde_json::from_value(json).internal_context("the document holds something unexpected")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wire written before conversions existed - a plain value of its
    /// source - reads with none, and becomes a map once one is chosen.
    #[test]
    fn a_wire_in_the_old_plain_form_reads_with_no_conversion() {
        let doc = LoroDoc::new();
        let scene = SceneId::from_raw(1);
        insert_scene(&doc, scene, "Scene 1", 0.0).unwrap();
        let to = InPin {
            node: "1:2".parse::<NodeId>().unwrap(),
            input: InputId(7),
        };
        let from = OutPin {
            node: "1:1".parse::<NodeId>().unwrap(),
            output: OutputId(3),
        };
        let plain = serde_json::json!({ "node": from.node.to_string(), "output": "3" });
        scene_child(&doc, scene, WIRES)
            .unwrap()
            .insert(&wire_key(to), to_loro(&plain).unwrap())
            .unwrap();

        let read = |doc: &LoroDoc| match scenes(doc).unwrap().remove(&scene).unwrap().source {
            SceneSource::Graph(graph) => (graph.wires, graph.conversions),
            SceneSource::Format(_) | SceneSource::AuthoredTable(_) => panic!("a graph"),
        };
        let (wires, conversions) = read(&doc);
        assert_eq!(wires, BTreeSet::from([Wire { from, to }]));
        assert!(conversions.is_empty());

        let chosen = Conversion {
            kind: Some(slots::WireReading::NumberToInteger(slots::Rounding::Ceil)),
            ..Conversion::default()
        };
        set_wire_conversion(&doc, scene, to, Some(&chosen)).unwrap();
        let (wires, conversions) = read(&doc);
        assert_eq!(wires, BTreeSet::from([Wire { from, to }]));
        assert_eq!(conversions.get(&to), Some(&chosen));
    }

    /// Each part is written on its own: one no longer chosen goes, the
    /// others stay.
    #[test]
    fn a_part_back_at_its_default_leaves_the_wire() {
        let doc = LoroDoc::new();
        let scene = SceneId::from_raw(1);
        insert_scene(&doc, scene, "Scene 1", 0.0).unwrap();
        let wire = Wire {
            from: OutPin {
                node: "1:1".parse::<NodeId>().unwrap(),
                output: OutputId(0),
            },
            to: InPin {
                node: "1:2".parse::<NodeId>().unwrap(),
                input: InputId(0),
            },
        };
        add_wire(&doc, scene, wire).unwrap();
        let conversion_of =
            |doc: &LoroDoc| match scenes(doc).unwrap().remove(&scene).unwrap().source {
                SceneSource::Graph(graph) => graph.conversions.get(&wire.to).copied(),
                SceneSource::Format(_) | SceneSource::AuthoredTable(_) => panic!("a graph"),
            };
        let rounded_and_wrapped = Conversion {
            kind: Some(slots::WireReading::NumberToInteger(slots::Rounding::Ceil)),
            domain: Some(slots::DomainFit::Wrap),
            ..Conversion::default()
        };
        set_wire_conversion(&doc, scene, wire.to, Some(&rounded_and_wrapped)).unwrap();
        let wrapped = Conversion {
            kind: None,
            ..rounded_and_wrapped
        };
        set_wire_conversion(&doc, scene, wire.to, Some(&wrapped)).unwrap();
        assert_eq!(conversion_of(&doc), Some(wrapped));
        set_wire_conversion(&doc, scene, wire.to, None).unwrap();
        assert_eq!(conversion_of(&doc), None);
    }

    /// Never left out: the files it reads would then look unused, and a
    /// cleanup would remove them.
    #[test]
    fn a_scene_of_a_kind_this_version_does_not_read_is_an_error() {
        let doc = LoroDoc::new();
        let old = doc
            .get_map(SCENES)
            .insert_container(&SceneId::from_raw(1).to_string(), LoroMap::new())
            .unwrap();
        old.insert(NAME, "old.fs").unwrap();
        old.insert(KIND, "isf").unwrap();
        old.insert("fragment", "void main() {}").unwrap();
        insert_scene(&doc, SceneId::from_raw(2), "Scene 1", 0.0).unwrap();

        assert!(scenes(&doc).is_err());
    }
}
