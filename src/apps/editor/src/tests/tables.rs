//! Tables the user authors: a new one is a project scene whose rows the
//! document holds and writes into the project's folder, an edit to a cell
//! rewrites that file with no recompile, and an edit to a column changes the
//! table's schema.

use super::undo;
use crate::command::commands::{project, table};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::{Asset, AssetFile, SceneId};
use crate::project::PlaceAt;
use crate::test_harness::TestEditor;
use ::table::{CsvCells, TableSource};
use coollab_scenes::FileSource;
use egui::Pos2;
use slots::{SlotId, TypeKind};
use std::path::PathBuf;

/// Makes a table, its UiNode placed and selected, and answers its scene.
fn new_table(editor: &mut TestEditor) -> SceneId {
    let scene = editor.shown_scene();
    let CommandCompletion::Done(CommandOutput::Json(answer)) = editor
        .run_command(table::New {
            place_at: Some(PlaceAt {
                scene,
                at: Pos2::ZERO,
            }),
        })
        .unwrap()
    else {
        panic!("a new table answers its scene");
    };
    serde_json::from_value(answer["scene"].clone()).unwrap()
}

fn source(editor: &TestEditor, scene: SceneId) -> TableSource<crate::document::AssetId> {
    match editor.document().scene(scene).unwrap().file_source() {
        Some(FileSource::Table(table)) => table.clone(),
        other => panic!("expected a table, got {other:?}"),
    }
}

fn rows_asset(editor: &TestEditor, scene: SceneId) -> Asset {
    editor.document().assets()[&source(editor, scene).rows].clone()
}

/// The file the project's folder holds for the table's rows.
fn rows_file(editor: &TestEditor, scene: SceneId) -> PathBuf {
    let folder = editor.projects().current.as_ref().unwrap().folder();
    folder.join(rows_asset(editor, scene).path(source(editor, scene).rows))
}

fn cells_on_disk(editor: &TestEditor, scene: SceneId) -> CsvCells {
    CsvCells::parse(&std::fs::read(rows_file(editor, scene)).unwrap()).unwrap()
}

fn id(id: &str) -> SlotId {
    SlotId::new(id).unwrap()
}

#[test]
fn a_new_table_holds_its_rows_and_writes_them_into_the_project() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);

    let columns: Vec<String> = source(&editor, scene)
        .columns
        .iter()
        .map(|column| column.id.to_string())
        .collect();
    assert_eq!(columns, ["x", "y"]);
    let AssetFile::Authored { text, .. } = rows_asset(&editor, scene).file else {
        panic!("the document holds a new table's rows");
    };
    assert_eq!(
        std::fs::read_to_string(rows_file(&editor, scene)).unwrap(),
        text
    );
    assert!(editor.document().interface(scene).is_some());
}

/// The rows' file changes, the scene's source does not: the table is read
/// again by its file's version, never compiled again. Undo puts the cell
/// back, on disk too.
#[test]
fn a_cell_edit_rewrites_the_rows_without_a_recompile() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    let before = source(&editor, scene);
    let compiles = editor.compiles_ended();
    let old = cells_on_disk(&editor, scene)
        .cell(1, &id("y"))
        .unwrap()
        .to_owned();

    editor
        .run_command_from_json(
            "table.set_cell",
            serde_json::json!({ "scene": scene, "row": 1, "column": "y", "text": "0.1" }),
        )
        .unwrap();
    assert_eq!(cells_on_disk(&editor, scene).cell(1, &id("y")), Some("0.1"));
    assert_eq!(source(&editor, scene), before);
    assert_eq!(editor.compiles_ended(), compiles);

    undo(&mut editor);
    assert_eq!(
        cells_on_disk(&editor, scene).cell(1, &id("y")),
        Some(old.as_str())
    );
}

#[test]
fn rows_are_added_and_removed() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    let count = cells_on_disk(&editor, scene).rows().len();

    editor
        .run_command(table::AddRow { scene, at: Some(0) })
        .unwrap();
    let cells = cells_on_disk(&editor, scene);
    assert_eq!(cells.rows().len(), count + 1);
    assert_eq!(cells.cell(0, &id("x")), Some("0"));

    editor
        .run_command(table::RemoveRow { scene, row: 0 })
        .unwrap();
    assert_eq!(cells_on_disk(&editor, scene).rows().len(), count);
    assert!(matches!(
        editor
            .run_command(table::RemoveRow { scene, row: count })
            .unwrap(),
        CommandCompletion::Unavailable { .. }
    ));
}

/// A column added is in the schema, and in every row of the file.
#[test]
fn a_column_added_changes_the_schema() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);

    editor
        .run_command(table::AddColumn {
            scene,
            column: id("size"),
            kind: TypeKind::Integer,
        })
        .unwrap();
    let column = source(&editor, scene)
        .columns
        .into_iter()
        .find(|column| column.id == id("size"))
        .unwrap();
    assert_eq!(column.kind, TypeKind::Integer);
    assert_eq!(
        cells_on_disk(&editor, scene).cell(0, &id("size")),
        Some("0")
    );

    editor
        .run_command(table::SetColumn {
            scene,
            column: id("size"),
            new_id: id("count"),
            kind: TypeKind::Number,
            role: None,
        })
        .unwrap();
    let ids: Vec<String> = source(&editor, scene)
        .columns
        .iter()
        .map(|column| column.id.to_string())
        .collect();
    assert_eq!(ids, ["x", "y", "count"]);
    assert_eq!(
        cells_on_disk(&editor, scene).cell(0, &id("count")),
        Some("0")
    );

    editor
        .run_command(table::RemoveColumn {
            scene,
            column: id("count"),
        })
        .unwrap();
    assert_eq!(source(&editor, scene).columns.len(), 2);
    assert_eq!(
        cells_on_disk(&editor, scene).column_index(&id("count")),
        None
    );
}

/// An imported CSV is copied in, as an image is; made editable, its rows
/// are held by the project and edited like a new table's.
#[test]
fn an_imported_csv_is_made_editable() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("words.csv");
    std::fs::write(&path, "word,weight\nstar,3\nmoon,1\n").unwrap();
    editor
        .run_command(project::Import {
            paths: vec![path],
            large_files: None,
            place_at: None,
        })
        .unwrap();
    editor.settle();
    let scene = editor
        .document()
        .file_scenes()
        .find(|(_, scene)| matches!(scene.file_source(), Some(FileSource::Table(_))))
        .unwrap()
        .0;
    assert!(matches!(
        rows_asset(&editor, scene).file,
        AssetFile::Stored { .. }
    ));
    assert!(matches!(
        editor
            .run_command(table::SetCell {
                scene,
                row: 0,
                column: id("weight"),
                text: "5".to_owned(),
            })
            .unwrap(),
        CommandCompletion::Unavailable { .. }
    ));

    editor.run_command(table::MakeEditable { scene }).unwrap();
    assert!(matches!(
        rows_asset(&editor, scene).file,
        AssetFile::Authored { .. }
    ));
    editor
        .run_command(table::SetCell {
            scene,
            row: 0,
            column: id("weight"),
            text: "5".to_owned(),
        })
        .unwrap();
    let cells = cells_on_disk(&editor, scene);
    assert_eq!(cells.cell(0, &id("weight")), Some("5"));
    assert_eq!(cells.cell(1, &id("word")), Some("moon"));
}

/// Two headers normalizing alike give `x` and `x_2`: made editable, each
/// column is headed by its id, so removing `x` leaves `x_2` its cells.
#[test]
fn removing_a_column_never_shifts_another_columns_id() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("pairs.csv");
    std::fs::write(&path, "x,X\n1,2\n").unwrap();
    editor
        .run_command(project::Import {
            paths: vec![path],
            large_files: None,
            place_at: None,
        })
        .unwrap();
    editor.settle();
    let scene = editor
        .document()
        .file_scenes()
        .find(|(_, scene)| matches!(scene.file_source(), Some(FileSource::Table(_))))
        .unwrap()
        .0;
    editor.run_command(table::MakeEditable { scene }).unwrap();

    editor
        .run_command(table::RemoveColumn {
            scene,
            column: id("x"),
        })
        .unwrap();
    let ids: Vec<String> = source(&editor, scene)
        .columns
        .iter()
        .map(|column| column.id.to_string())
        .collect();
    assert_eq!(ids, ["x_2"]);
    assert_eq!(cells_on_disk(&editor, scene).cell(0, &id("x_2")), Some("2"));
}
