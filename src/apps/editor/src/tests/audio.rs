//! The audio input this machine hears: its device chosen in the machine's settings, opened while
//! something hears it, and what keeps it from being heard shown as a status.

use super::place;
use crate::command::commands::{audio_window, machine_settings, preview};
use crate::errors::StatusKey;
use crate::settings::{MachineSettings, SettingsFile};
use crate::test_harness::TestEditor;
use control::{AudioInputChoice, AudioInputDevice};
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

/// Opens the Audio window, which hears the input, until it hears the stand-in device.
fn hear_the_test_input(editor: &mut TestEditor) {
    editor.run_command(audio_window::Open).unwrap();
    editor.step_until("the test input heard", |editor| {
        editor.controller_devices().audio_input_name().as_deref() == Some("Test input")
    });
    assert!(editor.errors.status(&StatusKey::AudioDevice).is_none());
}

/// The device is the machine's, so it stays chosen after a restart, set as the Audio window sets
/// it: the device it lists, with its id.
#[test]
fn the_audio_input_chosen_is_still_heard_after_a_restart() {
    let mut editor = TestEditor::new();
    hear_the_test_input(&mut editor);
    editor.step_until("the devices listed", |editor| {
        !editor.controller_devices().audio_input_devices().is_empty()
    });
    let listed = editor.controller_devices().audio_input_devices().remove(0);
    assert!(listed.id.is_some());
    let renamed = AudioInputChoice::Device(AudioInputDevice {
        name: "Test input, renamed".to_owned(),
        ..listed
    });
    choose_input(&mut editor, &renamed);

    let mut editor = editor.restart();
    assert_eq!(editor.settings().machine.audio_input, renamed);
    hear_the_test_input(&mut editor);
}

/// A device saved by its name alone, as before ids were, is still found by it.
#[test]
fn an_audio_input_saved_by_its_name_is_still_heard() {
    let mut editor = TestEditor::starting_with(|directories| {
        std::fs::create_dir_all(&directories.machine).unwrap();
        std::fs::write(
            directories.machine.join(MachineSettings::FILE),
            r#"{ version: 1, data: { audio_input: { Named: "Test input" } } }"#,
        )
        .unwrap();
    });
    assert_eq!(
        editor.settings().machine.audio_input,
        AudioInputChoice::Device(AudioInputDevice {
            id: None,
            name: "Test input".to_owned(),
        })
    );
    hear_the_test_input(&mut editor);
}

/// A device chosen but plugged in under neither its id nor its name says so, while
/// something hears the input, here the Audio window's level meter, and no longer once a device
/// plugged in is chosen.
#[test]
fn a_missing_audio_input_is_a_status_while_heard() {
    let mut editor = TestEditor::new();
    let mixer = AudioInputDevice {
        id: Some("usb:mixer".to_owned()),
        name: "Mixer".to_owned(),
    };
    choose_input(&mut editor, &AudioInputChoice::Device(mixer));
    editor.settle();
    assert!(editor.errors.status(&StatusKey::AudioDevice).is_none());

    editor.run_command(audio_window::Open).unwrap();
    editor.step_until("the missing device shown", |editor| {
        editor.errors.status(&StatusKey::AudioDevice).is_some()
    });
    let missing = editor.take_error().unwrap();
    assert_eq!(missing.kind(), utils::ErrorKind::User);

    choose_input(&mut editor, &AudioInputChoice::Default);
    editor.step_until("the default device opened", |editor| {
        editor.errors.status(&StatusKey::AudioDevice).is_none()
    });
}

/// The left channel's last sample the preview's last step heard, if it heard any.
pub(super) fn last_left_sample(editor: &TestEditor) -> Option<f32> {
    last_left_samples(editor).last().copied()
}

/// The left channel the preview's last step heard.
pub(super) fn last_left_samples(editor: &TestEditor) -> Vec<f32> {
    let argument = editor.preview_audio_argument();
    let Some(Data::Buffer(left)) = argument.first() else {
        panic!("the audio argument starts with the left channel, not {argument:?}");
    };
    left.elements::<f32>().unwrap().to_vec()
}

/// A scene hearing the audio keeps the input open while previewed: the preview's steps hear what
/// the input gives, and a paused preview the samples of its last step.
#[test]
fn the_preview_hears_the_input_frozen_while_paused() {
    let mut editor = TestEditor::new();
    place(&mut editor, "audio.fs", Pos2::ZERO);
    editor
        .controller_devices()
        .push_audio_input_samples(&[0.25, -0.25]);
    editor.step_until("the preview hears the pushed samples", |editor| {
        last_left_sample(editor) == Some(0.25)
    });

    editor.run_command(preview::Pause).unwrap();
    editor.settle();
    editor
        .controller_devices()
        .push_audio_input_samples(&[0.75, -0.75]);
    editor.settle();
    assert_eq!(last_left_sample(&editor), Some(0.25), "frozen while paused");

    editor.run_command(preview::Play).unwrap();
    editor.step_until(
        "the preview hears the samples pushed while paused",
        |editor| last_left_sample(editor) == Some(0.75),
    );
}
