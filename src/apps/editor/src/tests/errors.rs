//! The error sink as the user meets it: toasts, the preview's status, the
//! UiNode a compile error points at, and the view that goes there.

use super::{
    connect, load_library_file_after_opening, open_nodes_menu, place, reload_library_file, replaced,
};
use crate::command::commands;
use crate::document::test_support::location;
use crate::errors::StatusKey;
use crate::test_harness::TestEditor;
use coollab_scenes::LibraryFileChange;
use egui::{Key, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use utils::{DebugOptionValue, ErrorKind, user_error};

/// A bug of ours asks to be reported; a user's mistake does not.
#[test]
fn only_an_internal_error_asks_to_be_reported() {
    let mut editor = TestEditor::new();
    editor
        .run_command(commands::tasks::StartDummy {
            seconds: 0.0,
            fail: true,
        })
        .unwrap();
    // The job runs on a worker, which `settle` does not wait for.
    let mut error = None;
    editor.step_until("the failed job is reported", |editor| {
        error = editor.take_error();
        error.is_some()
    });
    assert_eq!(error.map(|error| error.kind()), Some(ErrorKind::Internal));
    editor.settle();
    assert!(
        editor
            .ui()
            .query_by_label("🙏🙏🙏 Please report this bug 🙏🙏🙏")
            .is_some()
    );

    editor.ui().get_by_label("Close").click();
    editor.settle();
    assert!(
        editor
            .ui()
            .query_by_label("🙏🙏🙏 Please report this bug 🙏🙏🙏")
            .is_none()
    );
}

/// The compile error is a status: it stays while the graph is broken, and
/// goes with the edit that fixes it rather than with the next error.
#[test]
fn a_compile_error_clears_once_the_graph_is_fixed() {
    let mut editor = TestEditor::new();
    let broken = place(&mut editor, "broken.fs", Pos2::ZERO);
    assert_ne!(
        editor.take_error().expect("the broken shader").kind(),
        ErrorKind::Internal
    );
    assert!(editor.errors.status(&StatusKey::Compile).is_some());

    editor
        .run_command(commands::graph::Delete {
            nodes: vec![broken],
            wires: Vec::new(),
            bridges: Vec::new(),
        })
        .unwrap();
    editor.settle();
    assert!(editor.errors.status(&StatusKey::Compile).is_none());
}

/// A `fault.*` option shows its pretend error for as long as it is on, of
/// the kind it stands for, and turning it off clears it as a fix would.
#[test]
fn a_fault_option_shows_its_error_until_turned_off() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let faults = [
        ("fault.compile_error", StatusKey::Compile, ErrorKind::User),
        ("fault.render_error", StatusKey::Render, ErrorKind::Internal),
        ("fault.call_error", StatusKey::Render, ErrorKind::User),
        (
            "fault.gpu_device_lost",
            StatusKey::GpuDevice,
            ErrorKind::User,
        ),
        (
            "fault.audio_device",
            StatusKey::AudioDevice,
            ErrorKind::User,
        ),
        (
            "fault.render_warning",
            StatusKey::RenderWarning,
            ErrorKind::Unsupported,
        ),
    ];
    for (id, key, kind) in faults {
        let set = |value| commands::debug_options::Set {
            id: id.to_owned(),
            value: DebugOptionValue::Switch(value),
        };
        editor.run_command(set(true)).unwrap();
        editor.settle();
        assert_eq!(
            editor.take_error().map(|error| error.kind()),
            Some(kind),
            "{id}"
        );
        assert!(editor.errors.status(&key).is_some(), "{id}");
        if key == StatusKey::Compile {
            assert_eq!(
                editor.errors.status(&key).unwrap().nodes(),
                [node],
                "the compile error points at the previewed node"
            );
        }
        editor.run_command(set(false)).unwrap();
        editor.settle();
        assert!(editor.errors.status(&key).is_none(), "{id}");
    }
}

/// A render out of GPU memory halts the preview rather than failing again at every frame, each
/// try dropping the whole cache: its error stays once the memory would be there, until a restart
/// (report 2026-12-09-6cbd7d58).
#[test]
fn a_preview_out_of_gpu_memory_halts_until_its_time_is_reset() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let set = |value| commands::debug_options::Set {
        id: "fault.out_of_gpu_memory".to_owned(),
        value: DebugOptionValue::Switch(value),
    };
    editor.run_command(set(true)).unwrap();
    editor.step();
    editor.run_command(set(false)).unwrap();
    editor.settle();
    assert!(editor.errors.status(&StatusKey::Render).is_some());
    while editor.take_error().is_some() {}

    editor.run_command(commands::preview::ResetTime).unwrap();
    editor.settle();
    assert!(editor.errors.status(&StatusKey::Render).is_none());
}

/// `canvas.focus` moves the view to the UiNodes, over a few frames.
#[test]
fn focusing_brings_a_node_into_view() {
    let mut editor = TestEditor::new();
    let far = place(&mut editor, "generator.fs", Pos2::new(5000.0, 5000.0));
    editor.settle();
    assert!(editor.node_graph().canvas.view.center.x < 1000.0);

    editor
        .run_command(commands::canvas::Focus {
            target: commands::canvas::FocusTarget::Nodes(vec![far]),
        })
        .unwrap();
    editor.settle();
    let center = editor.node_graph().canvas.view.center;
    assert!(center.x > 4900.0 && center.y > 4900.0, "view at {center:?}");
}

/// Fails `count` dummy jobs and takes their errors, so each one's toast is
/// up.
fn fail_dummies(editor: &mut TestEditor, count: usize) {
    for _ in 0..count {
        editor
            .run_command(commands::tasks::StartDummy {
                seconds: 0.0,
                fail: true,
            })
            .unwrap();
    }
    let mut taken = 0;
    editor.step_until("every failed job is reported", |editor| {
        while editor.take_error().is_some() {
            taken += 1;
        }
        taken == count
    });
    editor.settle();
}

/// Toasts stack: each one below the last, none drawn over another.
#[test]
fn toasts_do_not_overlap() {
    let mut editor = TestEditor::new();
    fail_dummies(&mut editor, 2);
    let rects = |label: &str| -> Vec<egui::Rect> {
        editor
            .ui()
            .get_all_by_label(label)
            .map(|node| node.rect())
            .collect()
    };
    let headers = rects("🙏🙏🙏 Please report this bug 🙏🙏🙏");
    let closes = rects("Close");
    assert_eq!((headers.len(), closes.len()), (2, 2));
    assert!(!headers[0].intersects(headers[1]), "{headers:?}");
    assert!(!closes[0].intersects(closes[1]), "{closes:?}");
    for close in &closes {
        for header in &headers {
            assert!(!close.intersects(*header), "{close:?} over {header:?}");
        }
    }
}

/// Each toast's "Details" opens its own panel, not every toast's.
#[test]
fn details_open_on_one_toast_only() {
    let mut editor = TestEditor::new();
    fail_dummies(&mut editor, 2);
    assert_eq!(editor.ui().query_all_by_label("Copy").count(), 0);
    editor
        .ui()
        .get_all_by_label("Details")
        .next()
        .unwrap()
        .click();
    editor.settle();
    assert_eq!(editor.ui().query_all_by_label("Copy").count(), 1);
}

/// The preview says why the graph does not build - the cause, not only the
/// outermost context - and links to the UiNode at fault.
#[test]
fn a_build_error_shows_its_cause_and_where_it_is() {
    let mut editor = TestEditor::new();
    let image = place(&mut editor, "generator.fs", Pos2::ZERO);
    let orphan = place(
        &mut editor,
        "float_then_image.fs",
        Pos2::new(5000.0, 5000.0),
    );
    connect(&mut editor, image, orphan, "input_image");
    // Its image input is now a float that sizes a pass, which an image can't
    // drive; the wire into it is kept, so the UiNode can't be built.
    let image_now_a_float = r#"/*{ "INPUTS": [{ "NAME": "inputImage", "TYPE": "float" }],
"PASSES": [{ "TARGET": "small", "WIDTH": "$inputImage", "HEIGHT": "$inputImage" }, {}] }*/
void main() { gl_FragColor = vec4(inputImage); }"#;
    load_library_file_after_opening(&mut editor, "float_then_image.fs", image_now_a_float);
    editor
        .run_command(commands::scene::UpdateAllFromOrigin)
        .unwrap();
    super::render_node(&mut editor, orphan);
    let error = editor.take_error().expect("the node can't be built");
    assert!(error.has_context(), "a chain to show: {error:?}");
    assert!(
        editor
            .ui()
            .query_by_label_contains(error.message())
            .is_some(),
        "the cause {:?} is shown",
        error.message()
    );
    assert_eq!(
        editor
            .errors
            .status(&StatusKey::Compile)
            .map(|report| report.nodes().to_vec()),
        Some(vec![orphan])
    );

    editor.ui().get_by_label("Show me where").click();
    editor.settle();
    let center = editor.node_graph().canvas.view.center;
    assert!(center.x > 4900.0 && center.y > 4900.0, "view at {center:?}");
}

/// A library file that loads, but differently from what it asked for, says so
/// as its status - a feature we lack, so the user can ask for it - and the
/// status goes once the file loads cleanly.
#[test]
fn a_library_file_that_loads_with_a_warning_keeps_it_as_its_status() {
    let mut editor = TestEditor::new();
    let at = location("future.fs");
    let future = r#"/*{ "ISFVSN": "3", "INPUTS": [] }*/
void main() { gl_FragColor = vec4(1.0); }"#;
    reload_library_file(&mut editor, "future.fs", future);
    let status = editor.errors.status(&StatusKey::LibraryFile(at.clone()));
    assert_eq!(
        status.map(|report| report.error.kind()),
        Some(ErrorKind::Unsupported)
    );
    editor.settle();
    assert!(editor.take_error().is_some());

    reload_library_file(
        &mut editor,
        "future.fs",
        &replaced(future, "\"3\"", "\"2\""),
    );
    assert!(editor.errors.status(&StatusKey::LibraryFile(at)).is_none());
}

/// A library file that does not load says so as a toast, and a search for it lists it, greyed
/// out, rather than nothing - until it is removed.
#[test]
fn a_library_file_that_does_not_load_is_toasted_and_found_greyed_out() {
    let mut editor = TestEditor::new();
    let broken = location("Broken.clbbrick");
    editor.apply_library_reload(
        vec![LibraryFileChange::Invalid {
            location: broken.clone(),
            error: user_error!("the brick does not parse"),
            imports: None,
        }],
        None,
    );
    assert_eq!(editor.errors.take_new_reports().len(), 1, "toasted");
    editor.settle();
    assert_eq!(
        editor.take_error().map(|error| error.kind()),
        Some(ErrorKind::User)
    );

    let search_broken = |editor: &mut TestEditor| {
        open_nodes_menu(editor, None);
        editor.type_into("Search", "Broken");
        let found = editor.ui().query_by_label("Broken");
        let is_disabled = found.map(|row| row.accesskit_node().is_disabled());
        editor.ui().key_press(Key::Escape);
        editor.settle();
        is_disabled
    };
    assert_eq!(search_broken(&mut editor), Some(true));

    editor.apply_library_reload(vec![LibraryFileChange::Remove(broken)], None);
    assert_eq!(search_broken(&mut editor), None);
}
