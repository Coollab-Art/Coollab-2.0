//! The audio input this machine hears: its device chosen in the machine's settings, opened while
//! something hears it, and what keeps it from being heard shown as a status.

use super::place;
use crate::command::commands::{audio_window, machine_settings, preview};
use crate::errors::StatusKey;
use crate::test_harness::TestEditor;
use control::AudioInputChoice;
use egui::Pos2;
use runtime::Data;
use serde_json::json;

fn choose_input(editor: &mut TestEditor, choice: &AudioInputChoice) {
    editor
        .run_command(machine_settings::Set {
            id: "audio_input".to_owned(),
            value: json!(choice),
        })
        .unwrap();
}

/// The device is the machine's, so it stays chosen after a restart, set as the Audio window sets
/// it.
#[test]
fn the_audio_input_chosen_is_still_chosen_after_a_restart() {
    let mut editor = TestEditor::new();
    let mixer = AudioInputChoice::Named("Mixer".to_owned());
    choose_input(&mut editor, &mixer);
    let editor = editor.restart();
    assert_eq!(editor.settings().machine.audio_input, mixer);
}

/// A device chosen but not plugged in says so while something hears the input, here the Audio
/// window's level meter, and no longer once a device plugged in is chosen.
#[test]
fn a_missing_audio_input_is_a_status_while_heard() {
    let mut editor = TestEditor::new();
    choose_input(&mut editor, &AudioInputChoice::Named("Mixer".to_owned()));
    editor.settle();
    assert!(editor.errors.status(&StatusKey::AudioDevice).is_none());

    editor.run_command(audio_window::Open).unwrap();
    editor.step_until("the missing device shown", |editor| {
        editor.errors.status(&StatusKey::AudioDevice).is_some()
    });
    assert!(editor.take_error().is_some());

    choose_input(&mut editor, &AudioInputChoice::Default);
    editor.step_until("the default device opened", |editor| {
        editor.errors.status(&StatusKey::AudioDevice).is_none()
    });
}

/// The left channel's last sample the preview's last step heard, if it heard any.
fn last_left_sample(editor: &TestEditor) -> Option<f32> {
    let argument = editor.preview_audio_argument();
    let Some(Data::Buffer(left)) = argument.first() else {
        panic!("the audio argument starts with the left channel, not {argument:?}");
    };
    left.elements::<f32>().unwrap().last().copied()
}

/// A scene hearing the audio keeps the input open while previewed: the preview's steps hear what
/// the input gives, and a paused preview the samples of its last step.
#[test]
fn the_preview_hears_the_input_frozen_while_paused() {
    let mut editor = TestEditor::new();
    place(&mut editor, "audio.fs", Pos2::ZERO);
    editor
        .controller_devices()
        .push_audio_samples(&[0.25, -0.25]);
    editor.step_until("the preview hears the pushed samples", |editor| {
        last_left_sample(editor) == Some(0.25)
    });

    editor.run_command(preview::Pause).unwrap();
    editor.settle();
    editor
        .controller_devices()
        .push_audio_samples(&[0.75, -0.75]);
    editor.settle();
    assert_eq!(last_left_sample(&editor), Some(0.25), "frozen while paused");

    editor.run_command(preview::Play).unwrap();
    editor.step_until(
        "the preview hears the samples pushed while paused",
        |editor| last_left_sample(editor) == Some(0.75),
    );
}
