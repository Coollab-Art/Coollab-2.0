//! The Audio window: where the project's audio comes from - this machine's audio input, picked
//! among the devices plugged in, or a file of the project, played on the speakers - and its
//! level, opened from the View menu.

use crate::command::CommandQueue;
use crate::command::commands::{audio, audio_window, machine_settings};
use crate::command_button::{command_button, command_button_with};
use crate::controllers::Controllers;
use crate::document::{AssetId, AudioEnding, AudioSource, Document};
use crate::errors::show_error_body;
use control::{AudioInputChoice, AudioInputDevice, AudioSnapshot, Devices};
use egui::{Button, ComboBox, ProgressBar, RichText, Ui, Window};
use std::collections::BTreeMap;
use std::time::Duration;
use utils::{Clamped, MillisecondsShown, format_duration};
use web_time::Instant;

/// How much of the audio the level meter reads.
const METER_HISTORY: Duration = Duration::from_millis(100);

/// How often the meter moves: smooth enough to the eye, without running the editor's frames at
/// the screen's rate.
const METER_REFRESH: Duration = Duration::from_millis(33);

/// The level the meter shows empty: quieter is silence to it.
const METER_FLOOR_IN_DECIBELS: f32 = -60.0;

/// How much of the audio the window reads while `open`: the input is kept open for it, or the
/// file's history kept.
pub fn history_read(open: bool) -> Option<Duration> {
    open.then_some(METER_HISTORY)
}

/// The window, while open. `heard_at_in_nanoseconds` is the preview's last step's time: where a
/// file's level is read.
pub fn show_audio_window(
    ctx: &egui::Context,
    controllers: &Controllers,
    chosen: &AudioInputChoice,
    document: &Document,
    heard_at_in_nanoseconds: i64,
    commands: &mut CommandQueue,
) {
    if !controllers.audio_window_open {
        return;
    }
    let mut open = true;
    Window::new("Audio").open(&mut open).show(ctx, |ui| {
        let devices = controllers.devices();
        let source = document.audio_source();
        source_picker(ui, source, commands);
        ui.separator();
        let moving = match source {
            AudioSource::Live => {
                live_input(ui, chosen, devices, commands);
                devices.audio_input_name().is_some()
            }
            AudioSource::File {
                asset,
                name,
                ending,
            } => {
                file_section(ui, *asset, name, *ending, devices, commands);
                (devices.audio_playback())
                    .heard_time_in_nanoseconds(Instant::now())
                    .is_some()
            }
        };
        let (snapshot, _) = devices.heard_audio(
            source.heard_device(),
            heard_at_in_nanoseconds,
            METER_HISTORY,
        );
        level_meter(ui, &snapshot);
        // The level moves with no input event to run a frame, while the input is open or the
        // file plays.
        if moving {
            ui.ctx().request_repaint_after(METER_REFRESH);
        }
    });
    if !open {
        commands.push(audio_window::Close);
    }
}

/// Live input or a file, picked anew each time.
fn source_picker(ui: &mut Ui, source: &AudioSource, commands: &mut CommandQueue) {
    ui.horizontal(|ui| {
        let live = matches!(source, AudioSource::Live);
        command_button_with(
            ui,
            commands,
            Button::selectable(live, "Live input"),
            audio::SetSource {
                source: AudioSource::Live,
            },
        );
        command_button::<audio::PickFile>(ui, commands, Button::selectable(!live, "File..."));
    });
}

/// The input device this machine hears, its name and what keeps it from being heard.
fn live_input(
    ui: &mut Ui,
    chosen: &AudioInputChoice,
    devices: &Devices,
    commands: &mut CommandQueue,
) {
    device_combo(ui, chosen, devices, commands);
    match devices.audio_input_name() {
        Some(name) => ui.label(format!("Hearing {name}")),
        None => ui.weak("No device open"),
    };
    if let Some(problem) = devices.audio_input_problem() {
        show_error_body(ui, &problem);
    }
}

/// The project's file: its name, its duration, what plays past its end, the device playing it.
fn file_section(
    ui: &mut Ui,
    asset: AssetId,
    name: &str,
    ending: AudioEnding,
    devices: &Devices,
    commands: &mut CommandQueue,
) {
    let playback = devices.audio_playback();
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).strong());
        if let Some(duration) = playback.file_duration() {
            let nanoseconds = i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX);
            ui.weak(format_duration(nanoseconds, MillisecondsShown::WhenNonZero));
        }
    });
    let mut picked = ending;
    ComboBox::from_label("Past its end")
        .selected_text(ending_label(ending))
        .show_ui(ui, |ui| {
            for choice in [AudioEnding::Loop, AudioEnding::Silence] {
                ui.selectable_value(&mut picked, choice, ending_label(choice));
            }
        });
    if picked != ending {
        commands.push(audio::SetSource {
            source: AudioSource::File {
                asset,
                name: name.to_owned(),
                ending: picked,
            },
        });
    }
    match playback.output_device_name() {
        Some(device) => ui.label(format!("Playing on {device}")),
        None => ui.weak("No output device open"),
    };
    for problem in [playback.output_problem(), playback.file_problem()]
        .into_iter()
        .flatten()
    {
        show_error_body(ui, &problem);
    }
}

fn ending_label(ending: AudioEnding) -> &'static str {
    match ending {
        AudioEnding::Loop => "Loop",
        AudioEnding::Silence => "Silence",
    }
}

/// The input devices to pick from, the system's default first; a device chosen but missing stays
/// shown as chosen. Two devices of one name are two entries, told apart by a number.
fn device_combo(
    ui: &mut Ui,
    chosen: &AudioInputChoice,
    devices: &Devices,
    commands: &mut CommandQueue,
) {
    let labeled = labeled_devices(devices.audio_input_devices());
    let mut picked = chosen.clone();
    ComboBox::from_label("Input")
        .selected_text(choice_label(chosen, &labeled))
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut picked,
                AudioInputChoice::Default,
                choice_label(&AudioInputChoice::Default, &labeled),
            );
            for (device, label) in &labeled {
                ui.selectable_value(&mut picked, AudioInputChoice::Device(device.clone()), label);
            }
        });
    if picked != *chosen {
        commands.push(machine_settings::Set {
            id: "audio_input".to_owned(),
            value: serde_json::json!(picked),
        });
    }
}

/// Each device with the label it is listed by: its name, numbered from its second on among the
/// devices of that name - "USB Mic", "USB Mic (2)" - so two identical devices can be told apart.
fn labeled_devices(devices: Vec<AudioInputDevice>) -> Vec<(AudioInputDevice, String)> {
    let mut seen = BTreeMap::<String, usize>::new();
    devices
        .into_iter()
        .map(|device| {
            let count = seen.entry(device.name.clone()).or_default();
            *count += 1;
            let label = match *count {
                1 => device.name.clone(),
                count => format!("{} ({count})", device.name),
            };
            (device, label)
        })
        .collect()
}

/// What `choice` is shown as: a device listed as `labeled` labels it, one missing its name.
fn choice_label(choice: &AudioInputChoice, labeled: &[(AudioInputDevice, String)]) -> String {
    match choice {
        AudioInputChoice::Default => "The system's default".to_owned(),
        AudioInputChoice::Device(device) => (labeled.iter())
            .find(|(listed, _)| listed == device)
            .map_or_else(|| device.name.clone(), |(_, label)| label.clone()),
    }
}

/// Each channel's level in `snapshot`.
fn level_meter(ui: &mut Ui, snapshot: &AudioSnapshot) {
    ui.label(RichText::new("Level").strong());
    for (label, channel) in ["Left", "Right"].into_iter().zip(&snapshot.channels) {
        ui.horizontal(|ui| {
            ui.label(label);
            ui.add(ProgressBar::new(meter_fill(channel)).desired_height(8.0));
        });
    }
}

/// How full the meter is for `samples`: their RMS in decibels, from the floor to full scale.
fn meter_fill(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mean_square =
        samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
    let decibels = 10.0 * mean_square.max(f32::MIN_POSITIVE).log10();
    (1.0 - decibels / METER_FLOOR_IN_DECIBELS).clamped(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str) -> AudioInputDevice {
        AudioInputDevice {
            id: Some(id.to_owned()),
            name: name.to_owned(),
        }
    }

    /// Two devices of one name are listed apart, in list order, the first as it is named.
    #[test]
    fn devices_of_one_name_are_numbered() {
        let labeled = labeled_devices(vec![
            device("1", "USB Mic"),
            device("2", "Mixer"),
            device("3", "USB Mic"),
        ]);
        let labels: Vec<&str> = labeled.iter().map(|(_, label)| label.as_str()).collect();
        assert_eq!(labels[0], "USB Mic", "the first as it is named");
        assert!(labels[2].contains("USB Mic") && labels[2] != labels[0]);
        let second = AudioInputChoice::Device(device("3", "USB Mic"));
        assert_eq!(choice_label(&second, &labeled), labels[2]);
    }
}
