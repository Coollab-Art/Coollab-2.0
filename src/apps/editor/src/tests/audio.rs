//! The audio input this machine hears: its device chosen in the machine's settings, opened while
//! something hears it, and what keeps it from being heard shown as a status.

use crate::command::commands::{audio_window, machine_settings};
use crate::errors::StatusKey;
use crate::test_harness::TestEditor;
use control::AudioInputChoice;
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
/// window's level meter, and no longer once nothing does.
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
