//! The Audio window: the audio input this machine hears, picked among the devices plugged in, and
//! its level, opened from the View menu.

use crate::command::CommandQueue;
use crate::command::commands::{audio_window, machine_settings};
use crate::controllers::Controllers;
use crate::errors::show_error_body;
use control::{AudioInputChoice, AudioSnapshot, Devices};
use egui::{ComboBox, ProgressBar, RichText, Ui, Window};
use std::time::Duration;
use utils::Clamped;

/// How much of the audio the level meter reads.
const METER_HISTORY: Duration = Duration::from_millis(100);

/// How often the meter moves: smooth enough to the eye, without running the editor's frames at
/// the screen's rate.
const METER_REFRESH: Duration = Duration::from_millis(33);

/// The level the meter shows empty: quieter is silence to it.
const METER_FLOOR_IN_DECIBELS: f32 = -60.0;

/// How much of the audio the window reads while `open`: the input is kept open for it.
pub fn history_read(open: bool) -> Option<Duration> {
    open.then_some(METER_HISTORY)
}

pub fn show_audio_window(
    ctx: &egui::Context,
    controllers: &Controllers,
    chosen: &AudioInputChoice,
    commands: &mut CommandQueue,
) {
    if !controllers.audio_window_open {
        return;
    }
    let mut open = true;
    Window::new("Audio").open(&mut open).show(ctx, |ui| {
        let devices = controllers.devices();
        device_combo(ui, chosen, devices, commands);
        let device_name = devices.audio_device_name();
        match &device_name {
            Some(name) => ui.label(format!("Hearing {name}")),
            None => ui.weak("No device open"),
        };
        if let Some(problem) = devices.audio_problem() {
            show_error_body(ui, &problem);
        }
        level_meter(ui, &devices.audio_snapshot(METER_HISTORY));
        // The level of an open device moves with no input event to run a frame.
        if device_name.is_some() {
            ui.ctx().request_repaint_after(METER_REFRESH);
        }
    });
    if !open {
        commands.push(audio_window::Close);
    }
}

/// The input devices to pick from, the system's default first; a device chosen but missing stays
/// shown as chosen. Two devices of one name are two entries of that name, each its own device.
fn device_combo(
    ui: &mut Ui,
    chosen: &AudioInputChoice,
    devices: &Devices,
    commands: &mut CommandQueue,
) {
    let mut picked = chosen.clone();
    ComboBox::from_label("Input")
        .selected_text(choice_label(chosen))
        .show_ui(ui, |ui| {
            let choices = std::iter::once(AudioInputChoice::Default).chain(
                devices
                    .audio_devices()
                    .into_iter()
                    .map(AudioInputChoice::Device),
            );
            for choice in choices {
                let label = choice_label(&choice);
                ui.selectable_value(&mut picked, choice, label);
            }
        });
    if picked != *chosen {
        commands.push(machine_settings::Set {
            id: "audio_input".to_owned(),
            value: serde_json::json!(picked),
        });
    }
}

fn choice_label(choice: &AudioInputChoice) -> String {
    match choice {
        AudioInputChoice::Default => "The system's default".to_owned(),
        AudioInputChoice::Device(device) => device.name.clone(),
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
