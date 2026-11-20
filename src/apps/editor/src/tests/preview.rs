use super::library_copies::render;
use super::project::folder;
use super::{connect, place, reload_library_file};
use crate::command::commands;
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::NodeId;
use crate::errors::StatusKey;
use crate::project::MANIFEST;
use crate::test_harness::TestEditor;
use egui::Pos2;
use image::GenericImageView;

/// The user can fix it, so it must not read as a bug of ours.
#[test]
fn a_shader_that_does_not_compile_is_the_users_error() {
    let mut editor = TestEditor::new();
    place(&mut editor, "broken.fs", Pos2::ZERO);

    let error = editor.take_error().expect("the preview shows the error");
    assert_ne!(error.kind(), utils::ErrorKind::Internal);
}

/// The scenes of a graph compile together, yet the error points at the UiNode
/// whose scene does not compile, not at the UiNode previewed.
#[test]
fn a_scene_that_does_not_compile_upstream_points_at_its_node() {
    let mut editor = TestEditor::new();
    let broken = place(&mut editor, "broken.fs", Pos2::new(-300.0, 0.0));
    let post = place(&mut editor, "post.fs", Pos2::ZERO);
    connect(&mut editor, broken, post, "input_image");
    editor
        .run_command(commands::canvas::Select {
            nodes: [post].into(),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(
        editor
            .errors
            .status(&StatusKey::Compile)
            .map(|report| report.nodes().to_vec()),
        Some(vec![broken])
    );
    assert!(editor.take_error().is_some(), "the status was surfaced");
    // Previewed alone once placed, the broken scene surfaced it too.
    while editor.take_error().is_some() {}
}

/// A scene that compiles degraded still renders, and its UiNode says why.
#[test]
fn a_scene_s_compile_warning_is_reported_on_its_node() {
    const READS_EARLY: &str = r#"/*{ "PASSES": [{ "TARGET": "late" }, {}] }*/
void main() { gl_FragColor = IMG_THIS_PIXEL(late); }"#;
    let mut editor = TestEditor::new();
    reload_library_file(&mut editor, "reads_early.fs", READS_EARLY);
    let node = place(&mut editor, "reads_early.fs", Pos2::ZERO);
    editor.settle();
    assert!(
        editor
            .errors
            .status(&StatusKey::SceneWarning(node))
            .is_some()
    );
    assert!(editor.errors.status(&StatusKey::Compile).is_none());
    assert!(editor.take_error().is_some(), "the status was surfaced");
}

/// The PNGs come back from tasks that read the pixels back and encode them
/// off the UI thread; what a caller gets is the same image as before.
#[test]
fn screenshots_answer_a_png_of_the_expected_size() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);

    let sized = png_dimensions(editor.run_command(commands::render::Image {
        size: commands::render::RequestedSize {
            width: 7,
            height: 5,
        },
    }));
    assert_eq!(sized, (7, 5));

    let (width, height) = png_dimensions(editor.run_command(commands::preview::Screenshot));
    assert!(width > 0 && height > 0);

    let window = png_dimensions(editor.run_command(commands::window::Screenshot));
    let pixels_per_point = editor.ui().ctx.pixels_per_point();
    assert_eq!(
        window,
        (
            (1280.0 * pixels_per_point) as u32,
            (720.0 * pixels_per_point) as u32
        )
    );
}

/// An edit of the graph keeps the trail the preview drew; a restart starts
/// it over.
#[test]
fn an_edit_keeps_the_previews_state_and_a_restart_empties_it() {
    let mut editor = TestEditor::new();
    let unrelated = place(&mut editor, "generator.fs", Pos2::new(-300.0, 0.0));
    let trail = place(&mut editor, "trail.fs", Pos2::ZERO);
    for _ in 0..32 {
        editor.step();
    }
    let drawn = trail_red(&mut editor, trail);

    editor
        .run_command(commands::graph::Delete {
            nodes: vec![unrelated],
            wires: vec![],
            bridges: vec![],
        })
        .unwrap();
    editor.settle();
    assert!(trail_red(&mut editor, trail) >= drawn);

    editor.run_command(commands::preview::Restart).unwrap();
    editor.settle();
    assert!(trail_red(&mut editor, trail) < drawn);
}

/// Opening a project starts its preview over, even when it is the one
/// open before: its UiNodes are the same, but nothing of the preview it
/// replaces is carried into it.
#[test]
fn reopening_a_project_starts_its_preview_over() {
    let mut editor = TestEditor::new();
    let trail = place(&mut editor, "trail.fs", Pos2::ZERO);
    for _ in 0..32 {
        editor.step();
    }
    let drawn = trail_red(&mut editor, trail);
    editor.settle();
    let first = folder(&editor);

    editor.run_command(commands::project::New).unwrap();
    editor
        .run_command(commands::project::Open {
            path: first.join(MANIFEST),
        })
        .unwrap();
    editor.settle();
    assert!(trail_red(&mut editor, trail) < drawn);
}

/// Opening the project already open shows nothing of the preview it
/// replaces, and compiles again once a UiNode is previewed.
#[test]
fn reopening_the_open_project_compiles_its_preview_again() {
    let mut editor = TestEditor::new();
    let trail = place(&mut editor, "trail.fs", Pos2::ZERO);
    editor.settle();

    editor
        .run_command(commands::project::Open {
            path: folder(&editor).join(MANIFEST),
        })
        .unwrap();
    editor.settle();
    assert!(matches!(
        editor.run_command(commands::preview::Screenshot),
        Ok(CommandCompletion::Unavailable { .. })
    ));
    trail_red(&mut editor, trail);
}

/// A restart with nothing compiled would do nothing, so it says why instead.
#[test]
fn restarting_before_anything_compiled_is_unavailable() {
    let mut editor = TestEditor::new();
    assert!(matches!(
        editor.run_command(commands::preview::Restart),
        Ok(CommandCompletion::Unavailable { .. })
    ));
}

/// How far the trail got: the red of its buffer, which rises by about 4
/// each step it kept. A pixel, against `guidelines/editor.md`'s "assert
/// logical facts", on purpose: the state kept or emptied lives in a GPU
/// buffer, only observable in what it renders. The tests compare it with itself, so a restyle of the
/// trail keeps them meaningful.
fn trail_red(editor: &mut TestEditor, trail: NodeId) -> u8 {
    render(editor, trail).get_pixel(0, 0).0[0]
}

fn png_dimensions(completion: utils::Result<CommandCompletion>) -> (u32, u32) {
    let CommandCompletion::Done(CommandOutput::Image(png)) = completion.unwrap() else {
        panic!("a screenshot answers an image");
    };
    image::load_from_memory(&png).unwrap().dimensions()
}
