//! Project files: every change is saved as it is made, and the project the
//! editor had open is there again after a restart - whatever happened to the
//! last write. Several sessions writing one project: `sync`.

use super::{connect, generator_into_post, place, replaced, wires};
use crate::command::commands::project;
use crate::document::ASSETS_FOLDER;
use crate::project::{DOCUMENT_FORMAT, MANIFEST};
use crate::test_harness::TestEditor;
use egui::Pos2;
use std::path::{Path, PathBuf};

pub(super) fn folder(editor: &TestEditor) -> PathBuf {
    editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .folder()
        .to_owned()
}

/// Every file under `folder`, at any depth.
pub(super) fn files_under(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}

/// The one segment this session wrote to.
fn segment(editor: &TestEditor) -> PathBuf {
    let segments: Vec<PathBuf> = files_under(&folder(editor).join(".coollab").join("sync"))
        .into_iter()
        .filter(|file| {
            file.extension()
                .is_some_and(|extension| extension == "segment")
        })
        .collect();
    assert_eq!(segments.len(), 1);
    segments[0].clone()
}

#[test]
fn every_change_is_there_after_a_restart() {
    let mut editor = TestEditor::new();
    let (generator, post) = generator_into_post(&mut editor);
    let node = place(&mut editor, "post.fs", Pos2::new(40.0, 50.0));
    connect(&mut editor, post, node, "input_image");
    editor.settle();
    let wired = wires(&editor);

    let editor = editor.restart();
    let graph = editor.shown_graph();
    assert!(graph.contains(generator) && graph.contains(post));
    assert_eq!(graph.node(node).unwrap().pos, Pos2::new(40.0, 50.0));
    assert_eq!(wires(&editor), wired);
    assert!(
        !editor.history().can_undo(),
        "undo lasts the session it was made in"
    );
}

/// A crash in the middle of writing the last change loses that change only,
/// and says so.
#[test]
fn a_change_cut_short_by_a_crash_is_lost_with_a_warning() {
    let mut editor = TestEditor::new();
    let kept = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut bytes = std::fs::read(segment(&editor)).unwrap();
    bytes.extend_from_slice(&[200, 0, 0, 0, 1, 2, 3]);
    std::fs::write(segment(&editor), bytes).unwrap();

    let mut editor = editor.restart();
    assert!(editor.shown_graph().contains(kept));
    let warning = editor.take_error().unwrap();
    assert_eq!(warning.kind(), utils::ErrorKind::User);
    assert!(editor.take_error().is_none());
}

/// A project saved in a newer format than this Coollab reads is refused,
/// never misread: a newer one is started instead.
#[test]
fn a_project_of_a_newer_format_is_refused() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let newer = folder(&editor);
    let manifest = newer.join(MANIFEST);
    let text = std::fs::read_to_string(&manifest).unwrap();
    let id_line = text.lines().find(|line| line.contains("id")).unwrap();
    std::fs::write(
        &manifest,
        replaced(&text, id_line, &format!("{id_line}\n  format: 999,")),
    )
    .unwrap();

    let mut editor = editor.restart();
    let error = editor.take_error().expect("the project is refused");
    assert_eq!(error.kind(), utils::ErrorKind::User);
    assert_ne!(folder(&editor), newer);
}

/// A project of an older format is opened, and from then on records this
/// build's: what it now holds may be misread by the older builds.
#[test]
fn a_project_of_an_older_format_opens_and_takes_this_one() {
    let mut editor = TestEditor::new();
    let kept = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let older = folder(&editor);
    let manifest = older.join(MANIFEST);
    let current = format!("format: {DOCUMENT_FORMAT},");
    let text = std::fs::read_to_string(&manifest).unwrap();
    assert!(text.contains(&current), "{text}");
    std::fs::write(&manifest, replaced(&text, &current, "format: 1,")).unwrap();

    let editor = editor.restart();
    assert_eq!(folder(&editor), older);
    assert!(editor.shown_graph().contains(kept));
    let text = std::fs::read_to_string(&manifest).unwrap();
    assert!(text.contains(&current), "{text}");
}

/// Damage in the middle of the history is not a write cut short: the
/// project is not opened from what is left, and the user is told which file.
#[test]
fn a_damaged_project_is_not_opened() {
    let mut editor = TestEditor::new();
    // Settled in between, so each is a record of its own.
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let damaged = folder(&editor);
    let mut bytes = std::fs::read(segment(&editor)).unwrap();
    bytes[12] ^= 0xFF;
    std::fs::write(segment(&editor), bytes).unwrap();

    let mut editor = editor.restart();
    assert!(editor.take_error().is_some());
    assert_ne!(
        folder(&editor),
        damaged,
        "a new project was started instead"
    );
    // Its template's Output alone.
    assert_eq!(editor.shown_graph().nodes().count(), 1);
}

#[test]
fn a_new_project_holds_only_its_template_and_the_last_one_stays_recent() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let first = folder(&editor);

    editor.run_command(project::New).unwrap();
    // Its template's Output alone.
    assert_eq!(editor.shown_graph().nodes().count(), 1);
    assert_ne!(folder(&editor), first);
    assert_eq!(editor.settings().recent_projects[0], first);

    editor
        .run_command(project::Open {
            path: first.join(MANIFEST),
        })
        .unwrap();
    assert_eq!(editor.shown_graph().nodes().count(), 2);
}

/// A new project is written by its first change: one left untouched leaves
/// no folder behind, and is no project to open again.
#[test]
fn an_untouched_new_project_leaves_nothing_behind() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let first = folder(&editor);
    editor.run_command(project::New).unwrap();
    let untouched = folder(&editor);
    editor.settle();
    assert!(!untouched.exists());

    let mut editor = editor.restart();
    assert_eq!(folder(&editor), first);
    assert!(!untouched.exists());

    editor.run_command(project::New).unwrap();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    assert!(folder(&editor).join(MANIFEST).is_file());
    assert_eq!(editor.settings().recent_projects[0], folder(&editor));
}

/// "Save as" on an untitled project moves it: what was made there is in the
/// new folder, the untitled one is gone, and changes keep being saved.
#[test]
fn saving_an_untitled_project_as_moves_it() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let untitled = folder(&editor);
    let target = tempfile::tempdir().unwrap();
    let saved = target.path().join("My project");

    editor
        .run_command(project::SaveAs {
            path: saved.clone(),
        })
        .unwrap();
    assert_eq!(folder(&editor), saved);
    assert!(!untitled.exists());
    assert!(saved.join(MANIFEST).exists());
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();

    let editor = editor.restart();
    assert_eq!(folder(&editor), saved);
    // Beside the template's Output.
    assert_eq!(editor.shown_graph().nodes().count(), 3);
    assert!(!editor.settings().recent_projects.contains(&untitled));
}

/// A project is never written over.
/// A save never brings a project's folder back once it is gone - "Save as"
/// moving an untitled one away, the user deleting it: the open project says
/// it can't be saved instead.
#[test]
fn a_save_never_recreates_a_folder_that_is_gone() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let gone = folder(&editor);
    std::fs::remove_dir_all(&gone).unwrap();

    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    editor.settle();
    assert!(!gone.exists());
    assert!(editor.take_error().is_some());
    while editor.take_error().is_some() {}
}

#[test]
fn saving_as_into_a_folder_that_holds_something_is_refused() {
    let mut editor = TestEditor::new();
    let target = tempfile::tempdir().unwrap();
    std::fs::write(target.path().join("notes.txt"), "mine").unwrap();
    let before = folder(&editor);

    let result = editor.run_command(project::SaveAs {
        path: target.path().to_owned(),
    });
    assert!(result.is_err());
    assert_eq!(folder(&editor), before);
}

/// What the OS or a cloud drive adds to a folder is no reason to refuse it.
#[test]
fn saving_as_into_a_folder_holding_only_what_a_cloud_drive_adds_is_accepted() {
    let mut editor = TestEditor::new();
    let target = tempfile::tempdir().unwrap();
    for added in ["desktop.ini", ".DS_Store"] {
        std::fs::write(target.path().join(added), "").unwrap();
    }

    editor
        .run_command(project::SaveAs {
            path: target.path().to_owned(),
        })
        .unwrap();
    assert_eq!(folder(&editor), target.path());
}

/// The files an untitled project stores go with it.
#[test]
fn saving_an_untitled_project_as_brings_its_files() {
    let mut editor = TestEditor::new();
    let untitled = folder(&editor);
    let assets = untitled.join(ASSETS_FOLDER);
    utils::create_folder(&assets).unwrap();
    std::fs::write(assets.join("0.png"), "image").unwrap();
    let target = tempfile::tempdir().unwrap();
    let saved = target.path().join("My project");

    editor
        .run_command(project::SaveAs {
            path: saved.clone(),
        })
        .unwrap();
    let read = std::fs::read(saved.join(ASSETS_FOLDER).join("0.png")).unwrap();
    assert_eq!(read, b"image");
}

/// A cloud drive adds files of its own to the folders it syncs (Google
/// Drive's `desktop.ini`): the project opens as if they were not there
/// (report 2026-12-14-629f4d26).
#[test]
fn files_a_cloud_drive_adds_do_not_stop_a_project_opening() {
    let mut editor = TestEditor::new();
    let kept = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let project = folder(&editor);
    let coollab = project.join(".coollab");
    for added_to in [
        project.clone(),
        coollab.join("sync"),
        segment(&editor).parent().unwrap().to_owned(),
        coollab.join("snapshots"),
    ] {
        utils::create_folder(&added_to).unwrap();
        std::fs::write(added_to.join("desktop.ini"), "[.ShellClassInfo]").unwrap();
    }

    let mut editor = editor.restart();
    assert!(editor.take_error().is_none());
    assert_eq!(folder(&editor), project);
    assert!(editor.shown_graph().contains(kept));
}
