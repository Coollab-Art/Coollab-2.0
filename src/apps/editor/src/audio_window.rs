//! The Audio window: the audio input this machine hears, picked among the devices plugged in, and
//! its level, opened from the View menu.

use crate::command::CommandQueue;
use crate::command::commands::{audio_window, machine_settings};
use crate::controllers::Controllers;
use crate::errors::show_error_body;
use control::AudioInputChoice;
use egui::{ComboBox, ProgressBar, RichText, Ui, Window};
use std::time::Duration;

/// How much of the audio the level meter reads.
pub const METER_HISTORY: Duration = Duration::from_millis(100);

/// How often the meter moves: smooth enough to the eye, without running the editor's frames at
/// the screen's rate.
const METER_REFRESH: Duration = Duration::from_millis(33);

/// The level the meter shows empty: quieter is silence to it.
const METER_FLOOR_IN_DECIBELS: f32 = -60.0;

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
        device_combo(ui, chosen, &devices.audio_devices(), commands);
        match devices.audio_device_name() {
            Some(name) => ui.label(format!("Hearing {name}")),
            None => ui.weak("No device open"),
        };
        if let Some(problem) = devices.audio_problem() {
            show_error_body(ui, &problem);
        }
        ui.label(RichText::new("Level").strong());
        let snapshot = devices.audio_snapshot(METER_HISTORY);
        for (label, channel) in ["Left", "Right"].into_iter().zip(&snapshot.channels) {
            ui.horizontal(|ui| {
                ui.label(label);
                ui.add(ProgressBar::new(meter_fill(channel)).desired_height(8.0));
            });
        }
        // The level of an open device moves with no input event to run a frame.
        if devices.audio_device_name().is_some() {
            ui.ctx().request_repaint_after(METER_REFRESH);
        }
    });
    if !open {
        commands.push(audio_window::Close);
    }
}

/// The input devices to pick from, the system's default first; a device chosen but missing stays
/// shown as chosen.
fn device_combo(
    ui: &mut Ui,
    chosen: &AudioInputChoice,
    devices: &[String],
    commands: &mut CommandQueue,
) {
    let mut picked = chosen.clone();
    ComboBox::from_label("Input")
        .selected_text(choice_label(chosen))
        .show_ui(ui, |ui| {
            let choices = std::iter::once(AudioInputChoice::Default)
                .chain(devices.iter().cloned().map(AudioInputChoice::Named));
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
        AudioInputChoice::Named(name) => name.clone(),
    }
}

/// How full the meter is for `samples`: their RMS in decibels, from the floor to full scale.
fn meter_fill(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mean_square = samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
    let decibels = 10.0 * mean_square.max(f32::MIN_POSITIVE).log10();
    (1.0 - decibels / METER_FLOOR_IN_DECIBELS).clamp(0.0, 1.0)
}
