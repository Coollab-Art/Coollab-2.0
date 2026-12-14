//! A file as the project's audio: played on the output device - a stand-in here, which plays only
//! what a test asks -, the preview's clock following the time heard, and what plays past its end.

use super::audio::last_left_samples;
use super::place;
use crate::command::commands::{audio, history, preview, project, user_settings};
use crate::document::{AssetFile, AudioEnding, AudioSource};
use crate::errors::StatusKey;
use crate::project::ImportMode;
use crate::test_harness::TestEditor;
use control::STAND_IN_OUTPUT_RATE_IN_HERTZ;
use egui::Pos2;
use media::test_audio_file;
use std::time::Duration;

const SECOND: i64 = 1_000_000_000;

/// What `audio.fs` hears of the audio.
const HISTORY: Duration = Duration::from_millis(100);

/// Makes the test WAV what the project hears, until the stand-in output plays it.
pub(super) fn hear_the_test_file(editor: &mut TestEditor) {
    import_the_test_file(editor, None);
    editor.step_until("the file played on the test output", |editor| {
        let playback = editor.controller_devices().audio_playback();
        playback.file_duration().is_some() && playback.output_device_name().is_some()
    });
}

/// Imports the test WAV, as the Audio window's picker does.
fn import_the_test_file(editor: &mut TestEditor, large_files: Option<ImportMode>) {
    editor
        .run_command(project::Import {
            paths: vec![test_audio_file()],
            large_files,
            place_at: None,
        })
        .unwrap();
    editor.settle();
}

/// A song bigger than the user's limit asks whether to copy, link or move it, as a big video
/// does; linked, it is heard where it is.
#[test]
fn a_big_song_asks_how_to_bring_it_in() {
    let mut editor = TestEditor::new();
    editor
        .run_command(user_settings::Set {
            id: "import_ask_above_in_megabytes".to_owned(),
            value: serde_json::json!(0),
        })
        .unwrap();
    import_the_test_file(&mut editor, None);
    assert!(editor.large_import().is_some());
    assert_eq!(*editor.document().audio_source(), AudioSource::Live);

    import_the_test_file(&mut editor, Some(ImportMode::Link));
    let AudioSource::File { asset, .. } = editor.document().audio_source().clone() else {
        panic!("the project hears the song");
    };
    let file = &editor.document().assets()[&asset].file;
    assert!(matches!(file, AssetFile::Linked { .. }));
}

/// Plays `seconds` on the stand-in output.
fn play_on_the_output(editor: &TestEditor, seconds: f64) {
    let frames = (seconds * f64::from(STAND_IN_OUTPUT_RATE_IN_HERTZ)).round() as usize;
    (editor.controller_devices().audio_playback()).advance_stand_in_output(frames);
}

/// The preview's time.
fn time_of(editor: &TestEditor) -> i64 {
    editor.preview_clock().current().current_time_in_nanoseconds
}

fn assert_near(actual: i64, expected: i64) {
    assert!(
        (actual - expected).abs() < 1_000,
        "{actual} ns is not {expected} ns"
    );
}

/// The file picked is the project's, used though no scene names it, one undo taking it back to
/// the live input, and kept after a restart.
#[test]
fn the_file_heard_is_the_project_s() {
    let mut editor = TestEditor::new();
    hear_the_test_file(&mut editor);
    let AudioSource::File { name, ending, .. } = editor.document().audio_source().clone() else {
        panic!("the project hears the file");
    };
    assert!(name.contains("kicks_and_sweeps"));
    assert_eq!(ending, AudioEnding::Loop);
    assert!(editor.document().unused().assets.is_empty());

    editor.run_command(history::Undo).unwrap();
    assert_eq!(*editor.document().audio_source(), AudioSource::Live);
    editor.step_until("the output closed", |editor| {
        (editor.controller_devices().audio_playback())
            .output_device_name()
            .is_none()
    });
    editor.run_command(history::Redo).unwrap();

    let editor = editor.restart();
    assert!(matches!(
        editor.document().audio_source(),
        AudioSource::File { .. }
    ));
}

/// While the file plays, the preview's time is the time heard: it moves only by what the output
/// played, holds while paused, and the playback goes where a seek or a reset takes the time.
#[test]
fn the_clock_follows_the_time_heard() {
    let mut editor = TestEditor::new();
    hear_the_test_file(&mut editor);
    editor.step();
    let start = time_of(&editor);
    play_on_the_output(&editor, 1.0);
    editor.step();
    assert_near(time_of(&editor), start + SECOND);
    editor.step();
    assert_near(time_of(&editor), start + SECOND);

    editor.run_command(preview::Pause).unwrap();
    play_on_the_output(&editor, 1.0);
    editor.step();
    assert_near(time_of(&editor), start + SECOND);
    editor.run_command(preview::Play).unwrap();

    editor
        .run_command(preview::Seek {
            time_in_nanoseconds: 2 * SECOND,
            by: preview::SeekBy::Jump,
        })
        .unwrap();
    play_on_the_output(&editor, 0.5);
    editor.step();
    assert_near(time_of(&editor), 2 * SECOND + SECOND / 2);

    // Reset only once something is compiled.
    place(&mut editor, "audio.fs", Pos2::ZERO);
    editor.run_command(preview::ResetTime).unwrap();
    play_on_the_output(&editor, 0.5);
    editor.step();
    assert_near(time_of(&editor), SECOND / 2);
}

/// Varispeed: at 2x, a second played is two of the file.
#[test]
fn the_speed_plays_the_file_faster() {
    let mut editor = TestEditor::new();
    hear_the_test_file(&mut editor);
    editor
        .run_command(preview::SetSpeed { speed: 2.0 })
        .unwrap();
    editor.step();
    let start = time_of(&editor);
    play_on_the_output(&editor, 1.0);
    editor.step();
    assert_near(time_of(&editor), start + 2 * SECOND);
}

/// What the preview hears at `time_in_nanoseconds`, paused there once the file is decoded there.
fn heard_at(editor: &mut TestEditor, time_in_nanoseconds: i64) -> Vec<f32> {
    editor
        .run_command(preview::Seek {
            time_in_nanoseconds,
            by: preview::SeekBy::Jump,
        })
        .unwrap();
    editor.step_until("the file decoded there", |editor| {
        let playback = editor.controller_devices().audio_playback();
        playback.snapshot(time_in_nanoseconds, HISTORY).1
    });
    editor.step();
    last_left_samples(editor)
}

/// Past the file's end, Loop hears it again from its start, Silence hears nothing.
#[test]
fn past_its_end_the_file_loops_or_falls_silent() {
    let mut editor = TestEditor::new();
    place(&mut editor, "audio.fs", Pos2::ZERO);
    hear_the_test_file(&mut editor);
    editor.run_command(preview::Pause).unwrap();
    let after_the_start = SECOND / 2;
    let start = heard_at(&mut editor, after_the_start);
    assert!(start.iter().any(|sample| *sample != 0.0));
    let looped = heard_at(&mut editor, 4 * SECOND + after_the_start);
    assert_eq!(looped.len(), start.len());
    for (looped, start) in looped.iter().zip(&start) {
        assert!((looped - start).abs() < 1e-4, "{looped} is not {start}");
    }

    let AudioSource::File { asset, name, .. } = editor.document().audio_source().clone() else {
        panic!("the project hears the file");
    };
    editor
        .run_command(audio::SetSource {
            source: AudioSource::File {
                asset,
                name,
                ending: AudioEnding::Silence,
            },
        })
        .unwrap();
    let past = heard_at(&mut editor, 4 * SECOND + after_the_start);
    assert!(past.iter().all(|sample| *sample == 0.0));
}

/// No output device: the file is still heard by the scenes, at the wall clock's time, and a
/// status says what to do.
#[test]
fn a_missing_output_device_is_a_status() {
    let mut editor = TestEditor::new();
    (editor.controller_devices().audio_playback()).set_stand_in_output_plugged(false);
    import_the_test_file(&mut editor, None);
    editor.step_until("the missing output shown", |editor| {
        editor.errors.status(&StatusKey::AudioDevice).is_some()
    });
    let missing = editor.take_error().unwrap();
    assert!(!missing.fixes().is_empty());
}
