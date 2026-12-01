//! A Table of three words, their weight and their position, shown as the
//! editor's preview shows the UiNode placing it, whichever way the table
//! format holds its rows: authored in the app, its cells read from the tables
//! store (`test_authored`), or read from the CSV beside the test, whose
//! `position x` and `position y` columns read as one column of vectors
//! (`test_csv`). The two must give the same Table: the sun, the moon and the
//! star in that order, each position its two components.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use runtime::{AuthoredTables, ColumnId, NodeId, TableId};
use scene_format::{FileFormat, FileOnDisk, Scene, SceneHashes, SceneId, Scenes};
use slots::{ElementRole, Role, ValueType};
use std::collections::BTreeSet;
use std::path::Path;
use table::{AuthoredTable, Column, Row, RowId};

const ROOT: SceneId = SceneId::from_raw(0);
const WORDS: SceneId = SceneId::from_raw(1);
const WORDS_TABLE: TableId = TableId::from_raw(1);

pub fn test_authored() -> Result<Project> {
    let authored = words();
    let mut tables = AuthoredTables::new();
    tables.set(WORDS_TABLE, authored.cells()?);
    let source = SceneCopySource::Table(authored.source::<FileOnDisk>(WORDS_TABLE));
    Ok(Project {
        graph: placing_words(),
        shown: UiNodeIndex(0),
        scenes: scenes(source),
        authored: Authored {
            values: Vec::new(),
            tables,
        },
    })
}

pub fn test_csv() -> Result<Project> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/coollab_tests/table/words/words.csv");
    Ok(Project {
        graph: placing_words(),
        shown: UiNodeIndex(0),
        scenes: scenes(SceneCopySource::read(&path)?),
        authored: Authored::default(),
    })
}

/// A graph of one UiNode, placing the table.
fn placing_words() -> UiGraph {
    UiGraph {
        scene: ROOT,
        nodes: vec![UiNode {
            input_default: None,
            instance_label: "words".to_owned(),
            id: NodeId::new(0, 0),
            kind: UiNodeKind::Scene(PlacedScene::new(WORDS)),
            update_rate: UpdateRate::EveryFrame,
            split_inputs: BTreeSet::new(),
            enabled: true,
            compile_time_values: Default::default(),
            filter: Default::default(),
        }],
        connections: Vec::new(),
    }
}

fn scenes(words: SceneCopySource<FileOnDisk>) -> Scenes {
    let mut scenes = Scenes::new();
    let hashes = SceneHashes::of_whole_source(words.version_hash());
    scenes.insert_keeping_compiles(Scene::from_source(
        WORDS,
        "words",
        hashes,
        words.with_modules(SharedModuleResolver::none()),
    ));
    scenes
}

/// What `words.csv` holds, as the app holds a table authored in it: a
/// vector's components in one cell, separated by a space.
fn words() -> AuthoredTable {
    let column = |raw_id: u64, name: &str, value_type, role| Column {
        id: ColumnId::from_raw(raw_id),
        name: name.to_owned(),
        value_type,
        alpha: None,
        role,
        creation_rank: raw_id,
    };
    let columns = vec![
        column(0, "word", ValueType::Text, None),
        column(1, "weight", ValueType::Number, None),
        column(
            2,
            "position",
            ValueType::Vector2,
            Some(Role::Element(ElementRole::Position)),
        ),
    ];
    let rows = [
        ["sun", "2", "0.25 0.3"],
        ["moon", "1.25", "0.7 0.25"],
        ["star", "3.5", "0.5 0.7"],
    ]
    .into_iter()
    .zip(0..)
    .map(|(cells, raw_id)| Row {
        id: RowId::from_raw(raw_id),
        cells: columns
            .iter()
            .zip(cells)
            .map(|(column, cell)| (column.id, cell.to_owned()))
            .collect(),
    })
    .collect();
    AuthoredTable { columns, rows }
}
