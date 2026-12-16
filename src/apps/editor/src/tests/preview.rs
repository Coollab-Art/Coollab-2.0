use super::library_copies::render;
use super::project::folder;
use super::{connect, place, reload_library_file};
use crate::command::commands;
use crate::command::commands::preview::SeekBy;
use crate::command::{CoalesceKey, CommandCompletion, CommandOutput};
use crate::document::NodeId;
use crate::errors::StatusKey;
use crate::project::{MANIFEST, Playback, PreviewView, read_view};
use crate::test_harness::TestEditor;
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use image::GenericImageView;
use runtime::PlaybackSpeed;
use slots::SlotId;
use slots::prelude::{NumberValue, Value};
use utils::ErrorKind;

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
    super::render_node(&mut editor, post);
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

/// An edit of the graph keeps the trail the preview drew; a reset of its time starts
/// it over.
#[test]
fn an_edit_keeps_the_previews_state_and_a_reset_empties_it() {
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
            reconnections: vec![],
        })
        .unwrap();
    editor.settle();
    assert!(trail_red(&mut editor, trail) >= drawn);

    // Paused, so the frames the command's settling runs - its view saved - draw nothing back.
    editor.run_command(commands::preview::Pause).unwrap();
    editor.run_command(commands::preview::ResetTime).unwrap();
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
        editor.try_run_command(commands::preview::Screenshot),
        Ok(CommandCompletion::Unavailable { .. })
    ));
    trail_red(&mut editor, trail);
}

/// A reset with nothing compiled would do nothing, so it says why instead.
#[test]
fn resetting_the_time_before_anything_compiled_is_unavailable() {
    let mut editor = TestEditor::new();
    assert!(matches!(
        editor.try_run_command(commands::preview::ResetTime),
        Ok(CommandCompletion::Unavailable { .. })
    ));
}

/// An export writes the frame the preview shows, the trail it kept every
/// step it drew: with the preview's clock moved back to frame 0, a replay
/// from frame 0 would draw a frame or few.
#[test]
fn an_export_shows_the_previews_state_rather_than_a_replay() {
    let mut editor = TestEditor::new();
    let trail = place(&mut editor, "trail.fs", Pos2::ZERO);
    for _ in 0..32 {
        editor.step();
    }
    let drawn = trail_red(&mut editor, trail);
    editor.set_preview_time(0);
    let exported = export(&mut editor, 4, 4);
    assert!(exported.get_pixel(0, 0).0[0] >= drawn);
}

/// An export renders the preview's frame, whatever its time: ten hours in, a
/// replay from frame 0 would step two million frames.
#[test]
fn an_export_ten_hours_into_the_preview_renders_once() {
    const TEN_HOURS_IN_NANOSECONDS: i64 = 10 * 3600 * 1_000_000_000;
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.set_preview_time(TEN_HOURS_IN_NANOSECONDS);
    editor.step();
    assert_eq!(export(&mut editor, 3, 2).dimensions(), (3, 2));
}

/// Paused, frames pass and nothing moves - the trail, the steps, the time.
#[test]
fn a_paused_preview_stands_still() {
    let mut editor = TestEditor::new();
    let trail = place(&mut editor, "trail.fs", Pos2::ZERO);
    for _ in 0..8 {
        editor.step();
    }
    trail_red(&mut editor, trail);
    editor.run_command(commands::preview::Pause).unwrap();
    editor.step();
    let paused = (
        editor.preview_stepped_on(),
        editor.preview_clock().current(),
        trail_red(&mut editor, trail),
    );
    for _ in 0..8 {
        editor.step();
    }
    let later = (
        editor.preview_stepped_on(),
        editor.preview_clock().current(),
        trail_red(&mut editor, trail),
    );
    assert_eq!(paused, later);
}

/// Paused, an edit still reaches the graph: its values are applied without a step.
#[test]
fn a_paused_preview_takes_an_edit() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    editor.run_command(commands::preview::Pause).unwrap();
    editor.step();
    let stepped_on = editor.preview_stepped_on();
    editor
        .run_command(commands::graph::SetSlotValue {
            holder: node.into(),
            slot: SlotId::new("amount").unwrap(),
            value: Some(Value::Number(NumberValue(0.25))),
        })
        .unwrap();
    editor.step();
    assert_eq!(
        editor.slot_value_read(node, "amount"),
        Some(Value::Number(NumberValue(0.25)))
    );
    assert_eq!(editor.preview_stepped_on(), stepped_on);
}

/// Paused, stepping the time forward steps the preview once by the change, its state kept;
/// stepping it back or typing a time jumps there, told to one step, the frames after holding.
#[test]
fn a_step_forward_moves_by_the_change_and_a_jump_is_told_once() {
    let mut editor = TestEditor::new();
    let trail = place(&mut editor, "trail.fs", Pos2::ZERO);
    trail_red(&mut editor, trail);
    editor.run_command(commands::preview::Pause).unwrap();
    editor.step();
    let time = editor.preview_clock().time_in_nanoseconds();
    let stepped_on = |editor: &TestEditor| editor.preview_stepped_on().unwrap();
    let seek = |time, by| commands::preview::Seek {
        time_in_nanoseconds: time,
        by,
    };

    editor
        .run_command(seek(time + 2_000_000_000, SeekBy::Stepping))
        .unwrap();
    editor.step();
    let stepped = stepped_on(&editor);
    assert_eq!(stepped.frame_delta, std::time::Duration::from_secs(2));
    assert!(!stepped.time_jump);

    editor.run_command(seek(time, SeekBy::Stepping)).unwrap();
    editor.step();
    let jumped = stepped_on(&editor);
    assert_eq!(jumped.current_time_in_nanoseconds, time);
    assert!(jumped.time_jump);
    assert_eq!(jumped.step_index, stepped.step_index + 1);

    editor
        .run_command(seek(time + 60_000_000_000, SeekBy::Jump))
        .unwrap();
    editor.step();
    let typed = stepped_on(&editor);
    assert_eq!(typed.current_time_in_nanoseconds, time + 60_000_000_000);
    editor.step();
    assert_eq!(stepped_on(&editor), typed);
}

/// A speed stops nothing: pausing is how time stops.
#[test]
fn a_speed_of_zero_is_refused() {
    let mut editor = TestEditor::new();
    assert!(
        editor
            .run_command(commands::preview::SetSpeed { speed: 0.0 })
            .is_err()
    );
}

/// Play and Pause each do one thing: playing a playing preview has nothing to do.
#[test]
fn play_and_pause_are_available_only_to_change_something() {
    let mut editor = TestEditor::new();
    assert!(matches!(
        editor.try_run_command(commands::preview::Play),
        Ok(CommandCompletion::Unavailable { .. })
    ));
    editor.run_command(commands::preview::Pause).unwrap();
    assert!(!editor.preview_clock().is_playing());
    assert!(matches!(
        editor.try_run_command(commands::preview::Pause),
        Ok(CommandCompletion::Unavailable { .. })
    ));
    editor.run_command(commands::preview::Play).unwrap();
    assert!(editor.preview_clock().is_playing());
}

/// Reset while paused shows frame 0, stepped once to have a state to show; playing then moves
/// on from it rather than stepping frame 0 again.
#[test]
fn a_reset_while_paused_shows_frame_0_and_plays_on_from_it() {
    let mut editor = TestEditor::new();
    let trail = place(&mut editor, "trail.fs", Pos2::ZERO);
    for _ in 0..16 {
        editor.step();
    }
    let drawn = trail_red(&mut editor, trail);
    editor.run_command(commands::preview::Pause).unwrap();
    editor.run_command(commands::preview::ResetTime).unwrap();
    for _ in 0..4 {
        editor.step();
    }
    assert_eq!(editor.preview_clock().time_in_nanoseconds(), 0);
    let frame_0 = editor.preview_stepped_on().unwrap();
    assert_eq!((frame_0.frame_index, frame_0.step_index), (0, 0));
    assert!(trail_red(&mut editor, trail) < drawn);

    // Pushed rather than run, which would settle over many frames.
    editor.push_command(commands::preview::Play);
    editor.step();
    assert_eq!(editor.preview_stepped_on(), Some(frame_0));
    editor.step();
    let played = editor.preview_stepped_on().unwrap();
    assert_eq!((played.frame_index, played.step_index), (1, 1));
}

/// Reopening a project comes back to where its preview's time was and whether it played, this
/// user's, and to its speed, the project's.
#[test]
fn reopening_a_project_restores_its_playback() {
    const TIME: i64 = 90_000_000_000;
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    editor.run_command(commands::preview::Pause).unwrap();
    editor
        .run_command(commands::preview::Seek {
            time_in_nanoseconds: TIME,
            by: SeekBy::Jump,
        })
        .unwrap();
    editor
        .run_command(commands::preview::SetSpeed { speed: 0.5 })
        .unwrap();
    let first = folder(&editor);
    let views_folder = editor.projects().views_folder.clone();
    let id = editor.projects().current.as_ref().unwrap().id().to_owned();
    let expected = Playback { playing: false };
    editor.step_until("the view saved", |_| {
        read_view(&views_folder, &id)
            .ok()
            .flatten()
            .is_some_and(|view| {
                view.preview.time_in_nanoseconds == TIME && view.preview.playback == expected
            })
    });

    editor.run_command(commands::project::New).unwrap();
    editor.settle();
    assert!(editor.preview_clock().is_playing());
    assert_eq!(editor.document().playback_speed(), PlaybackSpeed::REAL_TIME);
    editor
        .run_command(commands::project::Open {
            path: first.join(MANIFEST),
        })
        .unwrap();
    editor.settle();
    assert_eq!(
        editor.document().playback_speed(),
        PlaybackSpeed::new(0.5).unwrap()
    );
    assert_eq!(
        PreviewView::of(editor.preview_clock()),
        PreviewView {
            time_in_nanoseconds: TIME,
            playback: expected
        }
    );
}

/// The GPU crashing on the preview pauses it, the project reopened included, so a scene too
/// heavy for the GPU does not crash it at every frame and every launch, until the user resumes
/// it (feedback 2026-12-12-fdbc76c9).
#[test]
fn a_gpu_crash_pauses_the_preview_until_resumed_even_once_reopened() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let fault = |value| commands::debug_options::Set::switch("fault.gpu_device_lost", value);
    editor.run_command(fault(true)).unwrap();
    editor.step();
    editor.run_command(fault(false)).unwrap();
    editor.settle();
    // The crash, told as the user's to act on, never as a bug.
    let take_user_errors = |editor: &mut TestEditor| {
        while let Some(error) = editor.take_error() {
            assert_eq!(error.kind(), ErrorKind::User, "{error}");
        }
    };
    take_user_errors(&mut editor);
    let is_paused = |editor: &mut TestEditor| {
        editor.errors.status(&StatusKey::GpuCrash).is_some()
            && matches!(
                editor.try_run_command(commands::preview::Screenshot),
                Ok(CommandCompletion::Unavailable { .. })
            )
    };
    assert!(is_paused(&mut editor));

    let crashed_project = folder(&editor);
    let views_folder = editor.projects().views_folder.clone();
    let id = editor.projects().current.as_ref().unwrap().id().to_owned();
    editor.step_until("the view saved", |_| {
        read_view(&views_folder, &id)
            .ok()
            .flatten()
            .is_some_and(|view| view.preview_crashed_the_gpu)
    });
    editor.run_command(commands::project::New).unwrap();
    editor.settle();
    assert!(editor.errors.status(&StatusKey::GpuCrash).is_none());
    editor
        .run_command(commands::project::Open {
            path: crashed_project.join(MANIFEST),
        })
        .unwrap();
    // What a reopened project previews is what is placed next, which an edit does not resume.
    place(&mut editor, "generator.fs", Pos2::new(100.0, 0.0));
    editor.settle();
    take_user_errors(&mut editor);
    assert!(is_paused(&mut editor));

    // From the button in place of the image.
    editor.ui().get_by_label("Resume the preview").click();
    editor.settle();
    assert!(editor.errors.status(&StatusKey::GpuCrash).is_none());
    assert!(!matches!(
        editor.try_run_command(commands::preview::Screenshot),
        Ok(CommandCompletion::Unavailable { .. })
    ));
}

/// A speed dragged in the playback bar is one undo entry, which undo takes back.
#[test]
fn a_speed_dragged_is_one_undo_entry() {
    let mut editor = TestEditor::new();
    for speed in [1.5, 2.0, 3.0] {
        editor
            .run_command(commands::preview::SetSpeed { speed })
            .unwrap();
    }
    editor
        .run_command(commands::history::EndEntry {
            key: CoalesceKey::PlaybackSpeed,
        })
        .unwrap();
    editor.step();
    assert_eq!(
        editor.document().playback_speed(),
        PlaybackSpeed::new(3.0).unwrap()
    );

    editor.run_command(commands::history::Undo).unwrap();
    editor.step();
    assert_eq!(editor.document().playback_speed(), PlaybackSpeed::REAL_TIME);
}

/// Opening the project open already keeps where its preview is, not where it was last saved.
#[test]
fn opening_the_open_project_again_keeps_its_time() {
    const TIME: i64 = 42_000_000_000;
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    editor.run_command(commands::preview::Pause).unwrap();
    editor
        .run_command(commands::preview::Seek {
            time_in_nanoseconds: TIME,
            by: SeekBy::Jump,
        })
        .unwrap();
    let path = folder(&editor).join(MANIFEST);
    editor
        .run_command(commands::project::Open { path })
        .unwrap();
    editor.settle();
    assert_eq!(editor.preview_clock().time_in_nanoseconds(), TIME);
    assert!(!editor.preview_clock().is_playing());
}

/// The image `render.export_image` writes at `width` by `height`.
pub(super) fn export(editor: &mut TestEditor, width: u32, height: u32) -> image::RgbaImage {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("export.png");
    editor
        .run_command(commands::render::ExportImage {
            path: path.clone(),
            size: commands::render::RequestedSize { width, height },
        })
        .unwrap();
    image::open(&path).unwrap().to_rgba8()
}

/// How far the trail got: the red of its buffer, which rises by about 4
/// each step it kept. A pixel, against `guidelines/editor.md`'s "assert
/// logical facts", on purpose: the state kept or emptied lives in a GPU
/// buffer, only observable in what it renders. The tests compare it with itself, so a restyle of the
/// trail keeps them meaningful.
fn trail_red(editor: &mut TestEditor, trail: NodeId) -> u8 {
    render(editor, trail).get_pixel(0, 0).0[0]
}

fn png_dimensions(output: utils::Result<CommandOutput>) -> (u32, u32) {
    let CommandOutput::Image(png) = output.unwrap() else {
        panic!("a screenshot answers an image");
    };
    image::load_from_memory(&png).unwrap().dimensions()
}
