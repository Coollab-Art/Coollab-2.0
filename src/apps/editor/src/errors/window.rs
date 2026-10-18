//! The Errors entry of the menu bar, counting the active statuses, and the
//! window it opens: what is wrong now, and everything reported this session.

use super::widget::{kind_label, show_location_link};
use super::{Errors, Report, StatusKey};
use crate::command::CommandQueue;
use egui::{RichText, Ui};

/// Drawn into `ui`, the right end of the menu bar.
pub fn show_errors_menu(ui: &mut Ui, errors: &mut Errors) {
    let active = errors.statuses().count();
    let title = if active == 0 {
        RichText::new("Errors")
    } else {
        RichText::new(format!("Errors ({active})")).color(ui.visuals().warn_fg_color)
    };
    if ui.button(title).clicked() {
        errors.window_open = !errors.window_open;
    }
}

pub fn show_errors_window(ctx: &egui::Context, errors: &mut Errors, commands: &mut CommandQueue) {
    if !errors.window_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Errors")
        .open(&mut open)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.heading("Now");
            if errors.statuses().next().is_none() {
                ui.label("Nothing is wrong.");
            }
            for (key, report) in errors.statuses() {
                show_row(ui, Some((key, false)), report);
                show_location_link(ui, report, commands);
            }
            ui.separator();
            ui.heading("This session");
            egui::ScrollArea::vertical().show(ui, |ui| {
                for entry in errors.history().rev() {
                    let status = entry.status.as_ref().map(|(key, cleared)| (key, *cleared));
                    show_row(ui, status, &entry.report);
                }
            });
        });
    errors.window_open = open;
}

fn show_row(ui: &mut Ui, status: Option<(&StatusKey, bool)>, report: &Report) {
    ui.horizontal_wrapped(|ui| {
        if let Some((key, cleared)) = status {
            let label = RichText::new(format!("{key:?}"));
            ui.label(if cleared {
                label.strikethrough()
            } else {
                label.strong()
            });
        }
        ui.label(kind_label(ui, report.error.kind()));
        ui.label(report.error.to_string());
    });
}
