//! Tables the user authors: a new one is a project scene whose cells the
//! document holds, a cell or row edit is read again by the preview with no
//! recompile, an edit to a column changes the table's schema, and a CSV is
//! only imported or exported.

use super::library_copies::render;
use super::project::{files_under, folder};
use super::{built_in, redo, reload_entry, undo};
use crate::command::commands::graph::{AddNode, Connect, SetPinValue};
use crate::command::commands::{canvas, preview, project, table};
use crate::command::{Command, CommandCompletion, CommandOutput};
use crate::document::test_support::{DISK_BRICK, KEYED_BRICK, brick_entry, input};
use crate::document::{NodeId, SceneId, TableAt, output_id};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use ::table::{AuthoredTable, ColumnAlpha, CsvCells};
use coollab_scenes::{CopySource, SceneCopySource};
use egui::Pos2;
use runtime::Data;
use slots::prelude::{BoolValue, IntegerValue, TextValue, Value};
use slots::{ElementRole, Role, SlotId, SlotPath, SlotType, ValueType};
use std::collections::BTreeSet;
use utils::AlreadyExists;

/// Makes a table, its UiNode placed and selected, and answers its scene.
pub(super) fn new_table(editor: &mut TestEditor) -> SceneId {
    let scene = editor.shown_scene();
    let CommandOutput::Json(answer) = editor
        .run_command(table::New {
            place_at: Some(PlaceAt::Free {
                scene,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap()
    else {
        panic!("a new table answers its scene");
    };
    serde_json::from_value(answer["scene"].clone()).unwrap()
}

pub(super) fn authored(editor: &TestEditor, scene: SceneId) -> AuthoredTable {
    editor
        .document()
        .scene(scene)
        .unwrap()
        .table()
        .expect("an authored table")
        .clone()
}

/// The cell of `row` in the column whose pin is `column`.
pub(super) fn cell(editor: &TestEditor, scene: SceneId, row: usize, column: &str) -> String {
    let table = authored(editor, scene);
    let column = table.columns_by_slot_id()[&id(column)];
    AuthoredTable::cell(&table.rows[row], column)
        .unwrap()
        .to_owned()
}

/// The ids of the members of the Table the scene outputs: what its pins
/// are.
fn interface_columns(editor: &TestEditor, scene: SceneId) -> Vec<String> {
    let interface = editor.document().interface(scene).unwrap();
    let SlotType::Bundle { bundle, .. } = interface.outputs[0].contract.slot_type() else {
        panic!("a Table is a Bundle");
    };
    bundle
        .members()
        .iter()
        .map(|member| member.id.to_string())
        .collect()
}

fn id(id: &str) -> SlotId {
    SlotId::new(id).unwrap()
}

/// Imports a CSV of `text` and answers its scene.
fn import_csv(editor: &mut TestEditor, text: &str) -> SceneId {
    import_csv_placed(editor, text, None)
}

/// Imports a CSV of `text`, a UiNode placed for it at `place_at`, and
/// answers its scene.
fn import_csv_placed(editor: &mut TestEditor, text: &str, place_at: Option<PlaceAt>) -> SceneId {
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("words.csv");
    std::fs::write(&path, text).unwrap();
    editor
        .run_command(project::Import {
            paths: vec![path],
            large_files: None,
            place_at,
        })
        .unwrap();
    editor.settle();
    editor
        .document()
        .copies_and_tables()
        .find(|(_, scene)| {
            matches!(
                scene.copy_source(),
                Some(CopySource::Scene(SceneCopySource::Table(_)))
            )
        })
        .unwrap()
        .0
}

#[test]
fn a_new_table_holds_its_cells_in_the_document_and_writes_no_file() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    editor.settle();

    assert_eq!(interface_columns(&editor, scene), ["x", "y"]);
    assert_eq!(authored(&editor, scene).rows.len(), 3);
    assert_eq!(cell(&editor, scene, 1, "y"), "0.25");
    let csv_files = files_under(&folder(&editor))
        .into_iter()
        .filter(|file| file.extension().is_some_and(|extension| extension == "csv"))
        .count();
    assert_eq!(csv_files, 0);
}

/// The cells change, the scene's columns do not: the preview reads the
/// table again by its version, never compiles it again. Undo puts the
/// cell back.
#[test]
fn a_cell_edit_is_read_again_without_a_recompile() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    editor.settle();
    let compiles = editor.compiles_ended();
    let old = cell(&editor, scene, 1, "y");

    editor
        .run_command_from_json(
            "table.set_cell",
            serde_json::json!({ "table": { "Scene": scene }, "row": 1, "column": "y", "text": "0.1" }),
        )
        .unwrap();
    editor.settle();
    assert_eq!(cell(&editor, scene, 1, "y"), "0.1");
    assert_eq!(editor.compiles_ended(), compiles);

    undo(&mut editor);
    editor.settle();
    assert_eq!(cell(&editor, scene, 1, "y"), old);
    assert_eq!(editor.compiles_ended(), compiles);
}

#[test]
fn rows_are_added_and_removed() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    let count = authored(&editor, scene).rows.len();

    editor
        .run_command(table::AddRow {
            table: Some(TableAt::Scene(scene)),
            index: Some(0),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(authored(&editor, scene).rows.len(), count + 1);
    assert_eq!(cell(&editor, scene, 0, "x"), "0");

    editor
        .run_command(table::RemoveRow {
            table: TableAt::Scene(scene),
            row: table::RowAt::Index(0),
        })
        .unwrap();
    assert_eq!(authored(&editor, scene).rows.len(), count);
    assert!(matches!(
        editor
            .try_run_command(table::RemoveRow {
                table: TableAt::Scene(scene),
                row: table::RowAt::Index(count)
            })
            .unwrap(),
        CommandCompletion::Unavailable { .. }
    ));
}

/// A column added, renamed and removed is the schema's, while the preview
/// renders: the executable compiled before reads the columns it was compiled
/// for, so no frame between an edit and its recompile fails.
#[test]
fn a_column_added_changes_the_schema() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    editor.settle();

    editor
        .run_command(table::AddColumn {
            scene: Some(scene),
            name: "Size".to_owned(),
            value_type: ValueType::Integer,
            alpha: None,
        })
        .unwrap();
    editor.settle();
    assert_eq!(interface_columns(&editor, scene), ["x", "y", "size"]);
    assert_eq!(cell(&editor, scene, 0, "size"), "0");

    editor
        .run_command(table::SetColumn {
            scene,
            column: id("size"),
            name: "count".to_owned(),
            value_type: ValueType::Number,
            alpha: None,
            role: None,
        })
        .unwrap();
    editor.settle();
    assert_eq!(interface_columns(&editor, scene), ["x", "y", "count"]);
    assert_eq!(cell(&editor, scene, 0, "count"), "0");

    editor
        .run_command(table::RemoveColumn {
            scene,
            column: id("count"),
        })
        .unwrap();
    editor.settle();
    assert_eq!(interface_columns(&editor, scene), ["x", "y"]);
}

/// A number column turned into a vector keeps each number as its first
/// component, so the table still renders, with no error; one undo puts back
/// the column and its cells.
#[test]
fn a_column_retyped_converts_its_cells() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    let node = node_placing(&editor, scene);
    editor
        .run_command(preview::ShowNode { node: Some(node) })
        .unwrap();
    editor.settle();
    let old = cell(&editor, scene, 1, "y");

    let set_value_type = |value_type| table::SetColumn {
        scene,
        column: id("y"),
        name: "y".to_owned(),
        value_type,
        alpha: None,
        role: None,
    };
    editor
        .run_command(set_value_type(ValueType::Vector2))
        .unwrap();
    editor.settle();
    assert_eq!(cell(&editor, scene, 1, "y"), format!("{old} 0"));

    undo(&mut editor);
    editor.settle();
    assert_eq!(cell(&editor, scene, 1, "y"), old);
    let table = authored(&editor, scene);
    assert_eq!(
        table.columns_by_slot_id()[&id("y")].value_type,
        ValueType::Number
    );
}

/// The role a user sets on a column is the one its Table's member plays;
/// undone, it plays none again.
#[test]
fn a_column_s_role_is_set_by_the_user_and_undone() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    editor.settle();
    let role_of_y = |editor: &TestEditor| {
        let interface = editor.document().interface(scene).unwrap();
        let SlotType::Bundle { bundle, .. } = interface.outputs[0].contract.slot_type() else {
            panic!("a Table is a Bundle");
        };
        (bundle.members().iter())
            .find(|member| member.id == id("y"))
            .unwrap()
            .role
            .clone()
    };
    assert_eq!(role_of_y(&editor), None);

    let opacity = Some(Role::Element(ElementRole::Opacity));
    editor
        .run_command(table::SetColumn {
            scene,
            column: id("y"),
            name: "y".to_owned(),
            value_type: ValueType::Number,
            alpha: None,
            role: opacity.clone(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(role_of_y(&editor), opacity);

    undo(&mut editor);
    editor.settle();
    assert_eq!(role_of_y(&editor), None);
}

/// Two columns of one name: the one made second has the suffix, and
/// neither is renamed.
#[test]
fn a_name_two_columns_share_is_told_apart_when_read() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    editor
        .run_command(table::AddColumn {
            scene: Some(scene),
            name: "x".to_owned(),
            value_type: ValueType::Number,
            alpha: None,
        })
        .unwrap();
    assert_eq!(interface_columns(&editor, scene), ["x", "y", "x_2"]);
    let names: Vec<String> = authored(&editor, scene)
        .columns
        .into_iter()
        .map(|column| column.name)
        .collect();
    assert_eq!(names, ["x", "y", "x"]);
}

/// An imported CSV is copied in, as an image is; made editable, its cells
/// are the document's and edited like a new table's.
#[test]
fn an_imported_csv_is_made_editable() {
    let mut editor = TestEditor::new();
    let scene = import_csv(&mut editor, "word,weight\nstar,3\nmoon,1\n");
    assert!(editor.document().scene(scene).unwrap().table().is_none());
    assert!(matches!(
        editor
            .try_run_command(table::SetCell {
                table: TableAt::Scene(scene),
                row: table::RowAt::Index(0),
                column: id("weight"),
                text: "5".to_owned(),
            })
            .unwrap(),
        CommandCompletion::Unavailable { .. }
    ));

    editor
        .run_command(table::MakeEditable { scene: Some(scene) })
        .unwrap();
    assert_eq!(interface_columns(&editor, scene), ["word", "weight"]);
    editor
        .run_command(table::SetCell {
            table: TableAt::Scene(scene),
            row: table::RowAt::Index(0),
            column: id("weight"),
            text: "5".to_owned(),
        })
        .unwrap();
    assert_eq!(cell(&editor, scene, 0, "weight"), "5");
    assert_eq!(cell(&editor, scene, 1, "word"), "moon");
}

/// Two headers normalizing alike give `x` and `x_2`, each named by its
/// header once editable: removing `x` leaves the other its cells, its pin
/// `x` again with no clash left.
#[test]
fn removing_a_column_leaves_another_its_cells() {
    let mut editor = TestEditor::new();
    let scene = import_csv(&mut editor, "x,X\n1,2\n");
    editor
        .run_command(table::MakeEditable { scene: Some(scene) })
        .unwrap();
    assert_eq!(interface_columns(&editor, scene), ["x", "x_2"]);

    editor
        .run_command(table::RemoveColumn {
            scene,
            column: id("x"),
        })
        .unwrap();
    assert_eq!(interface_columns(&editor, scene), ["x"]);
    assert_eq!(cell(&editor, scene, 0, "x"), "2");
}

/// Exported, a table reads back as the CSV it was made from; an existing
/// file is replaced only by the command that says so.
#[test]
fn a_table_is_exported_as_a_csv() {
    let mut editor = TestEditor::new();
    let scene = import_csv(&mut editor, "word,Weight\nstar,3\nmoon,1\n");
    editor
        .run_command(table::MakeEditable { scene: Some(scene) })
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("export.csv");

    editor
        .run_command(table::ExportCsv {
            scene,
            path: path.clone(),
        })
        .unwrap();
    editor.settle();
    let exported = CsvCells::parse(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        exported,
        CsvCells::parse(b"word,Weight\nstar,3\nmoon,1\n").unwrap()
    );

    let refused = editor
        .run_command(table::ExportCsv {
            scene,
            path: path.clone(),
        })
        .unwrap_err();
    assert!(refused.find::<AlreadyExists>().is_some());

    editor
        .run_command(table::SetCell {
            table: TableAt::Scene(scene),
            row: table::RowAt::Index(0),
            column: id("weight"),
            text: "4".to_owned(),
        })
        .unwrap();
    editor
        .run_command(table::ExportCsvAndOverwrite {
            scene,
            path: path.clone(),
        })
        .unwrap();
    editor.settle();
    let exported = CsvCells::parse(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(exported.cell(0, &id("weight")), Some("4"));
}

/// `position x`, `position y` are one column of vectors, playing the
/// position role, read from the file as from the document; exported, they
/// are two columns again.
#[test]
fn components_merge_into_one_column_read_from_the_file_or_the_document() {
    const CSV: &str = "name,position x,position y\nstar,1,2.5\nmoon,-3,4\n";
    let mut editor = TestEditor::new();
    let place_at = PlaceAt::Free {
        scene: editor.shown_scene(),
        top_left: Pos2::ZERO,
    };
    let scene = import_csv_placed(&mut editor, CSV, Some(place_at));
    let placed = node_placing(&editor, scene);
    super::preview(&mut editor, placed);
    editor.settle();
    let compiles = editor.compiles_ended();
    assert!(compiles > 0, "the preview reads the file");
    let position = |editor: &TestEditor| {
        let interface = editor.document().interface(scene).unwrap();
        let SlotType::Bundle { bundle, .. } = interface.outputs[0].contract.slot_type() else {
            panic!("a Table is a Bundle");
        };
        let member = bundle
            .members()
            .iter()
            .find(|member| member.id == id("position"))
            .unwrap()
            .clone();
        (member.slot_type, member.role)
    };
    let merged = (
        SlotType::Leaf(::table::column_type(ValueType::Vector2, None)),
        Some(Role::Element(ElementRole::Position)),
    );
    assert_eq!(position(&editor), merged);

    editor
        .run_command(table::MakeEditable { scene: Some(scene) })
        .unwrap();
    editor.settle();
    assert_eq!(position(&editor), merged);
    assert_eq!(cell(&editor, scene, 1, "position"), "-3 4");

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("export.csv");
    editor
        .run_command(table::ExportCsv {
            scene,
            path: path.clone(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), CSV);
}

/// A colour column's alpha is stored, read back after a restart, and dropped
/// when the column is retyped: only a colour has one.
#[test]
fn a_colour_column_keeps_its_alpha_and_only_a_colour_has_one() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    let alpha_of = |editor: &TestEditor, column: &str| {
        authored(editor, scene).columns_by_slot_id()[&id(column)].alpha
    };
    editor
        .run_command(table::AddColumn {
            scene: Some(scene),
            name: "tint".to_owned(),
            value_type: ValueType::Color,
            alpha: Some(ColumnAlpha::Straight),
        })
        .unwrap();
    editor
        .run_command(table::AddColumn {
            scene: Some(scene),
            name: "shade".to_owned(),
            value_type: ValueType::Color,
            alpha: None,
        })
        .unwrap();
    assert!(matches!(
        editor.try_run_command(table::AddColumn {
            scene: Some(scene),
            name: "size".to_owned(),
            value_type: ValueType::Number,
            alpha: Some(ColumnAlpha::Opaque),
        }),
        Ok(CommandCompletion::Unavailable { .. })
    ));
    let mut editor = editor.restart();
    assert_eq!(alpha_of(&editor, "tint"), Some(ColumnAlpha::Straight));
    assert_eq!(alpha_of(&editor, "shade"), Some(ColumnAlpha::Opaque));
    assert_eq!(cell(&editor, scene, 0, "tint"), "0 0 0 1");

    editor
        .run_command(table::SetColumn {
            scene,
            column: id("tint"),
            name: "tint".to_owned(),
            value_type: ValueType::Vector4,
            alpha: None,
            role: None,
        })
        .unwrap();
    assert_eq!(alpha_of(&editor, "tint"), None);
}

/// The project holds the table's cells: they are there again after a
/// restart.
#[test]
fn a_table_is_there_again_after_a_restart() {
    let mut editor = TestEditor::new();
    let scene = new_table(&mut editor);
    editor
        .run_command(table::SetCell {
            table: TableAt::Scene(scene),
            row: table::RowAt::Index(2),
            column: id("x"),
            text: "7".to_owned(),
        })
        .unwrap();
    editor.settle();
    let before = authored(&editor, scene);

    let editor = editor.restart();
    assert_eq!(authored(&editor, scene), before);
    assert_eq!(interface_columns(&editor, scene), ["x", "y"]);
}

/// Left without a table, the Table tab's buttons act on the table it shows:
/// that of the UiNode the preview renders, the last one selected.
#[test]
fn argument_less_commands_act_on_the_shown_table() {
    let mut editor = TestEditor::new();
    let other = new_table(&mut editor);
    let shown = new_table(&mut editor);
    let rows = authored(&editor, shown).rows.len();

    editor.run_command(table::AddRow::default()).unwrap();
    editor
        .run_command_from_json("table.add_column", serde_json::json!({}))
        .unwrap();
    assert_eq!(authored(&editor, shown).rows.len(), rows + 1);
    assert_eq!(interface_columns(&editor, shown), ["x", "y", "column"]);
    assert_eq!(authored(&editor, other).rows.len(), rows);
    assert_eq!(interface_columns(&editor, other), ["x", "y"]);
}

/// A table read from a file, shown, is made editable with no argument;
/// until then its rows are not the project's to add to.
#[test]
fn the_shown_imported_table_is_made_editable_without_arguments() {
    let mut editor = TestEditor::new();
    let place_at = PlaceAt::Free {
        scene: editor.shown_scene(),
        top_left: Pos2::ZERO,
    };
    let scene = import_csv_placed(&mut editor, "word,weight\nstar,3\n", Some(place_at));
    assert!(matches!(
        editor.try_run_command(table::AddRow::default()).unwrap(),
        CommandCompletion::Unavailable { .. }
    ));

    editor.run_command(table::MakeEditable::default()).unwrap();
    assert_eq!(cell(&editor, scene, 0, "word"), "star");
    assert!(matches!(
        editor
            .try_run_command(table::MakeEditable::default())
            .unwrap(),
        CommandCompletion::Unavailable { .. }
    ));
}

#[test]
fn argument_less_commands_are_unavailable_with_no_table_shown() {
    let mut editor = TestEditor::new();
    let mut is_unavailable = |command: Box<dyn Command>| {
        matches!(
            editor.try_run_boxed_command(command).unwrap(),
            CommandCompletion::Unavailable { .. }
        )
    };
    assert!(is_unavailable(Box::<table::AddRow>::default()));
    assert!(is_unavailable(Box::<table::AddColumn>::default()));
    assert!(is_unavailable(Box::<table::MakeEditable>::default()));
    assert!(is_unavailable(Box::<table::ExportCsvDialog>::default()));
}

/// The UiNode placing `scene`.
pub(super) fn node_placing(editor: &TestEditor, scene: SceneId) -> NodeId {
    editor
        .shown_graph()
        .nodes()
        .find(|(_, node)| node.payload.scene() == Some(scene))
        .unwrap()
        .0
}

/// Places Keep the first rows, built in, after a new table, wired to it:
/// answers the table's scene and the UiNode keeping its rows.
fn first_rows_of_a_new_table(editor: &mut TestEditor) -> (SceneId, NodeId) {
    let table = new_table(editor);
    let first_rows = placed_on(
        editor,
        "table.keep_first_rows",
        table,
        Pos2::new(300.0, 0.0),
    );
    (table, first_rows)
}

/// Places the built-in scene `id` at `pos`, the table `table` wired into
/// its input `table`, and selects and previews it: answers its UiNode.
fn placed_on(editor: &mut TestEditor, id: &str, table: SceneId, pos: Pos2) -> NodeId {
    let table_node = node_placing(editor, table);
    let placed = editor.node(AddNode {
        placing: built_in(id).into(),
        place_at: PlaceAt::Free {
            scene: editor.shown_scene(),
            top_left: pos,
        },
        input: None,
    });
    let table_output = editor.document().interface(table).unwrap().outputs[0]
        .contract
        .id
        .clone();
    editor
        .run_command(Connect {
            from: egui_noodle::OutPin {
                node: table_node,
                output: output_id(table_output.as_str()),
            },
            to: input(placed, "table"),
            quick_fix: None,
        })
        .unwrap();
    editor
        .run_command(canvas::Select {
            nodes: [placed].into(),
            wires: Default::default(),
        })
        .unwrap();
    super::preview(editor, placed);
    editor.settle();
    placed
}

/// The ids of the columns the pin `path` of `node` shows, on `side`.
fn pin_columns(editor: &TestEditor, node: NodeId, side: slots::Side, path: &str) -> Vec<String> {
    let pin_type = editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .pin_type_at(side, &SlotPath::parse(path).unwrap())
        .unwrap();
    let SlotType::Bundle { bundle, .. } = pin_type else {
        panic!("a Table is a Bundle");
    };
    bundle
        .members()
        .iter()
        .map(|member| member.id.to_string())
        .collect()
}

/// How many rows the preview's output Table has: the length of each of its
/// columns, all the same.
fn preview_rows(editor: &mut TestEditor) -> usize {
    let outputs = editor.render_preview_outputs().unwrap().unwrap();
    let lengths: BTreeSet<usize> = outputs
        .iter()
        .map(|output| match output {
            Data::Buffer(column) => column.known_len().unwrap(),
            other => panic!("a Table's column is a buffer, not {other:?}"),
        })
        .collect();
    assert_eq!(lengths.len(), 1, "every column has as many rows");
    lengths.into_iter().next().unwrap()
}

/// Keep the first rows, built in, placed from the library on a table: its
/// pins show the table's columns, and the preview keeps as many rows as its
/// count says, a new count read with no recompile.
#[test]
fn a_built_in_scene_keeps_the_first_rows_of_a_table() {
    let mut editor = TestEditor::new();
    let (table, first_rows) = first_rows_of_a_new_table(&mut editor);
    let rows = authored(&editor, table).rows.len();
    assert_eq!(
        pin_columns(&editor, first_rows, slots::Side::Input, "table"),
        ["x", "y"]
    );
    assert_eq!(
        pin_columns(&editor, first_rows, slots::Side::Output, "kept"),
        ["x", "y"]
    );
    // Its count defaults to more rows than the table has.
    assert_eq!(preview_rows(&mut editor), rows);

    let compiles = editor.compiles_ended();
    editor
        .run_command(SetPinValue {
            node: first_rows,
            pin: SlotId::new("count").unwrap(),
            value: Some(Value::Integer(IntegerValue(2))),
        })
        .unwrap();
    editor.settle();
    assert_eq!(preview_rows(&mut editor), 2);
    assert_eq!(editor.compiles_ended(), compiles);
}

/// Sort, built in, placed on two tables of other columns: each placement is
/// bound to its own, its pins showing its columns, and the selected one
/// sorts by the column its key names, a new key or order read with no
/// recompile.
#[test]
fn sort_is_bound_to_each_table_it_is_placed_on() {
    let mut editor = TestEditor::new();
    let place_at = PlaceAt::Free {
        scene: editor.shown_scene(),
        top_left: Pos2::new(0.0, 300.0),
    };
    let words = import_csv_placed(
        &mut editor,
        "word,weight\nstar,3\nmoon,1\nsun,2\n",
        Some(place_at),
    );
    let points = new_table(&mut editor);
    let sorts_points = placed_on(&mut editor, "table.sort", points, Pos2::new(300.0, 0.0));
    let sorts_words = placed_on(&mut editor, "table.sort", words, Pos2::new(300.0, 300.0));
    assert_eq!(
        pin_columns(&editor, sorts_points, slots::Side::Output, "sorted"),
        ["x", "y"]
    );
    assert_eq!(
        pin_columns(&editor, sorts_words, slots::Side::Output, "sorted"),
        ["word", "weight"]
    );
    // Its key names no column yet: the compile says so.
    while let Some(error) = editor.take_error() {
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }

    let compiles = editor.compiles_ended();
    let set = |editor: &mut TestEditor, pin: &str, value: Value| {
        editor
            .run_command(SetPinValue {
                node: sorts_words,
                pin: SlotId::new(pin).unwrap(),
                value: Some(value),
            })
            .unwrap();
        editor.settle();
    };
    set(
        &mut editor,
        "key",
        Value::Text(TextValue("weight".to_owned())),
    );
    assert_eq!(preview_words(&mut editor), ["moon", "sun", "star"]);
    set(&mut editor, "descending", Value::Bool(BoolValue(true)));
    assert_eq!(preview_words(&mut editor), ["star", "sun", "moon"]);
    set(
        &mut editor,
        "key",
        Value::Text(TextValue("word".to_owned())),
    );
    assert_eq!(preview_words(&mut editor), ["sun", "star", "moon"]);
    assert_eq!(editor.compiles_ended(), compiles);
}

/// The texts of the first column of the preview's output Table.
fn preview_words(editor: &mut TestEditor) -> Vec<String> {
    let outputs = editor.render_preview_outputs().unwrap().unwrap();
    let Some(Data::Buffer(words)) = outputs.first() else {
        panic!("a Table's column is a buffer, not {outputs:?}");
    };
    words.texts().unwrap().iter().map(str::to_owned).collect()
}

/// A project holding a built-in scene names it by its id: it opens again,
/// its UiNode bound and compiling.
#[test]
fn a_built_in_scene_is_there_again_after_a_restart() {
    let mut editor = TestEditor::new();
    let (_, first_rows) = first_rows_of_a_new_table(&mut editor);
    editor
        .run_command(SetPinValue {
            node: first_rows,
            pin: SlotId::new("count").unwrap(),
            value: Some(Value::Integer(IntegerValue(1))),
        })
        .unwrap();
    editor.settle();

    let mut editor = editor.restart();
    assert_eq!(
        pin_columns(&editor, first_rows, slots::Side::Output, "kept"),
        ["x", "y"]
    );
    editor
        .run_command(canvas::Select {
            nodes: [first_rows].into(),
            wires: Default::default(),
        })
        .unwrap();
    super::preview(&mut editor, first_rows);
    editor.settle();
    assert_eq!(preview_rows(&mut editor), 1);
}

/// A table wired into an input taking one number applies its UiNode to
/// every row: the wire is drawn double. That UiNode makes an image, which
/// no row can give yet: its pin is not drawn, and the compile says so.
#[test]
fn a_table_into_an_input_of_one_number_draws_its_wire_double() {
    let mut editor = TestEditor::new();
    let table = new_table(&mut editor);
    let table_node = node_placing(&editor, table);
    // The column an input reads is the one of its name.
    editor
        .run_command(table::SetColumn {
            scene: table,
            column: id("x"),
            name: "amount".to_owned(),
            value_type: ValueType::Number,
            alpha: None,
            role: None,
        })
        .unwrap();
    editor.settle();
    let post = super::place(&mut editor, "float_then_image.fs", Pos2::new(300.0, 0.0));
    let table_output = editor.document().interface(table).unwrap().outputs[0]
        .contract
        .id
        .clone();
    let wire = egui_noodle::Wire {
        from: egui_noodle::OutPin {
            node: table_node,
            output: output_id(table_output.as_str()),
        },
        to: input(post, "amount"),
    };
    editor
        .run_command(Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
    editor.settle();

    let applied = &editor.document().node(post).unwrap().payload;
    assert!(applied.reads_rows(wire.to.input));
    assert!(applied.output_pins().is_empty());
    let line = editor.node_graph().canvas.layout().wire(wire).unwrap().line;
    assert_eq!(line, egui_noodle::WireLine::Double);
    while let Some(error) = editor.take_error() {
        assert_eq!(error.kind(), utils::ErrorKind::Unsupported);
    }
}

/// A table wired into an input taking a whole table is taken whole: its
/// wire is a single line.
#[test]
fn a_table_into_an_input_of_a_table_draws_its_wire_single() {
    let mut editor = TestEditor::new();
    let (table, first_rows) = first_rows_of_a_new_table(&mut editor);
    let wire = editor
        .shown_graph()
        .wires()
        .iter()
        .copied()
        .find(|wire| wire.to.node == first_rows && wire.from.node == node_placing(&editor, table))
        .unwrap();
    assert!(
        !editor
            .document()
            .node(first_rows)
            .unwrap()
            .payload
            .reads_rows(wire.to.input)
    );
    let line = editor.node_graph().canvas.layout().wire(wire).unwrap().line;
    assert_eq!(line, egui_noodle::WireLine::Single);
}

/// A UiNode of keys (a Keyframes) holds the keys its input declares from the moment it is placed,
/// in the undo entry placing it: undoing takes them away with it, redoing brings both back.
#[test]
fn a_placed_ui_node_holds_its_declared_keys() {
    let mut editor = TestEditor::new();
    let node = super::place(&mut editor, "Bricks/Keyed.clbbrick", Pos2::ZERO);
    let keys = keys_of(node);
    let rows =
        |editor: &TestEditor| (editor.document().authored_table(&keys)).map(|held| held.rows.len());
    assert_eq!(rows(&editor), Some(2), "the two keys it declares");

    undo(&mut editor);
    assert!(editor.document().node(node).is_none());
    assert_eq!(rows(&editor), None);
    redo(&mut editor);
    assert_eq!(rows(&editor), Some(2));
    editor.settle();
    assert!(editor.take_error().is_none());
}

/// A UiNode whose scene gains a Table input - its Brick hot reloaded to a version declaring keys -
/// holds the table of it at once, which its preview reads.
#[test]
fn a_ui_node_whose_scene_gains_a_table_input_holds_its_table() {
    let mut editor = TestEditor::new();
    let reload = |editor: &mut TestEditor, text: &str| {
        reload_entry(
            editor,
            (brick_entry("Bricks/Gaining.clbbrick", text), Vec::new()),
        );
    };
    reload(&mut editor, DISK_BRICK);
    let node = super::place(&mut editor, "Bricks/Gaining.clbbrick", Pos2::ZERO);
    let keys = keys_of(node);
    assert!(editor.document().authored_table(&keys).is_none());

    reload(&mut editor, KEYED_BRICK);
    editor.settle();
    let held = editor.document().authored_table(&keys).unwrap();
    assert_eq!(held.rows.len(), 2, "the two keys it declares");
    render(&mut editor, node);
    assert!(editor.take_error().is_none());
}

/// Where the keys of the Keyframes UiNode `node` are.
pub(super) fn keys_of(node: NodeId) -> TableAt {
    TableAt::NodeInput {
        node,
        slot: SlotPath::of_slot(SlotId::new("keys").unwrap()),
    }
}
