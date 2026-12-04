use super::{is_shown, place};
use crate::command::{CommandCompletion, commands};
use crate::test_harness::TestEditor;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::kittest::Queryable;
use std::path::{Path, PathBuf};

fn set_path(editor: &mut TestEditor, path: &Path) {
    editor
        .run_command(commands::image_export_dialog::Set {
            width: None,
            height: None,
            path: Some(path.to_owned()),
        })
        .unwrap();
}

/// A preview to export, and the dialog open on `path`.
fn dialog_on(path: PathBuf) -> TestEditor {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    set_path(&mut editor, &path);
    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::E);
    editor.settle();
    editor
}

#[test]
fn ctrl_e_opens_the_dialog() {
    let mut editor = TestEditor::new();
    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::E);
    editor.settle();
    assert!(is_shown(&editor, "Export image"));
}

#[test]
fn enter_exports_to_the_path() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("image.png");
    let mut editor = dialog_on(path.clone());

    editor.ui().key_press(Key::Enter);
    editor.settle();

    assert!(image::open(&path).is_ok());
}

/// Replacing a file is always something the user was shown first.
#[test]
fn an_existing_file_is_replaced_only_through_replace() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("image.png");
    std::fs::write(&path, "not an image").unwrap();
    let mut editor = dialog_on(path.clone());

    assert!(is_shown(&editor, "Replace"));
    assert!(!is_shown(&editor, "Export"));
    editor.ui().get_by_label("Replace").click();
    editor.settle();
    assert!(image::open(&path).is_ok());
}

fn size(width: u32, height: u32) -> commands::render::RequestedSize {
    commands::render::RequestedSize { width, height }
}

fn is_unavailable(completion: CommandCompletion) -> bool {
    matches!(completion, CommandCompletion::Unavailable { .. })
}

/// `export_image` never replaces a file, it fails -
/// `export_image_and_overwrite` is the destructive one, and only it may.
#[test]
fn exporting_refuses_an_existing_file_and_replacing_overwrites_it() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("image.png");

    editor
        .run_command(commands::render::ExportImage {
            path: path.clone(),
            size: size(4, 3),
        })
        .unwrap();
    assert_eq!(image::image_dimensions(&path).unwrap(), (4, 3));

    // Whether the file exists is the export's to find out, off the UI thread.
    let again = editor.run_command(commands::render::ExportImage {
        path: path.clone(),
        size: size(8, 6),
    });
    assert!(again.is_err());
    assert_eq!(image::image_dimensions(&path).unwrap(), (4, 3));

    editor
        .run_command(commands::render::ExportImageAndOverwrite {
            path: path.clone(),
            size: size(8, 6),
        })
        .unwrap();
    assert_eq!(image::image_dimensions(&path).unwrap(), (8, 6));
}

/// The dialog's settings are what a plugin sets and exports with, without
/// the dialog ever being shown.
#[test]
fn the_dialog_exports_its_settings_while_closed() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("image.png");

    let completion = editor
        .try_run_command(commands::image_export_dialog::Export)
        .unwrap();
    assert!(is_unavailable(completion), "no path is set yet");

    editor
        .run_command(commands::image_export_dialog::Set {
            width: Some(5),
            height: None,
            path: Some(path.clone()),
        })
        .unwrap();
    editor
        .run_command(commands::image_export_dialog::Export)
        .unwrap();
    let full_hd_height = utils::ImageSize::FULL_HD.height();
    assert_eq!(image::image_dimensions(&path).unwrap(), (5, full_hd_height));
}

#[test]
fn setting_a_zero_size_is_an_error_and_keeps_the_last_one() {
    let mut editor = TestEditor::new();
    let before = editor.image_export_dialog().settings.clone();
    assert!(
        editor
            .run_command(commands::image_export_dialog::Set {
                width: Some(0),
                height: None,
                path: None,
            })
            .is_err()
    );
    assert_eq!(editor.image_export_dialog().settings, before);
}

/// The dialog checked the path before the file appeared: its export refuses
/// to replace it, and the dialog reopens, now offering to.
#[test]
fn an_export_that_finds_its_file_created_meanwhile_reopens_the_dialog() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("image.png");
    let mut editor = dialog_on(path.clone());
    std::fs::write(&path, b"made by someone else").unwrap();

    editor
        .run_command(commands::image_export_dialog::Export)
        .unwrap();
    editor.settle();

    let error = editor.take_error().expect("the export refused");
    assert!(error.find::<utils::AlreadyExists>().is_some());
    assert_eq!(std::fs::read(&path).unwrap(), b"made by someone else");
    assert!(is_shown(&editor, "Replace"));
}

/// A second export started while the first is still writing: each one says
/// how it went.
#[test]
fn two_exports_in_flight_both_report() {
    let folder = tempfile::tempdir().unwrap();
    let first = folder.path().join("first.png");
    let second = folder.path().join("second.png");
    let mut editor = dialog_on(first.clone());

    editor.ui().key_press(Key::Enter);
    editor.step();
    let _answer = editor.request(Box::new(commands::image_export_dialog::Set {
        width: None,
        height: None,
        path: Some(second.clone()),
    }));
    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::E);
    editor.step();
    editor.ui().key_press(Key::Enter);
    editor.step();
    editor.settle();

    assert!(image::open(&first).is_ok() && image::open(&second).is_ok());
    assert!(is_shown(&editor, "Exported first.png"));
    assert!(is_shown(&editor, "Exported second.png"));
}
