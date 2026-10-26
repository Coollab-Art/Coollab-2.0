//! The Browse button, and the OS save-file picker it opens. Native only: a
//! browser has no path to pick.

use super::set_path;
use crate::command::CommandOutput;
use crate::errors::{Errors, Location};
use crate::file_picker::pick_path;
use crate::widgets::{self, Enabled};
use egui::{Button, Ui};
use tasks::{TaskHandle, Tasks};
use winit::window::Window;

pub(super) fn show_browse_button(
    ui: &mut Ui,
    window: Option<&Window>,
    picking_file: &mut Option<TaskHandle<CommandOutput>>,
    tasks: &Tasks,
    errors: &mut Errors,
) {
    let enabled = Enabled::when(picking_file.is_none(), "The file picker is already open.");
    let clicked = widgets::add_enabled(ui, enabled, Button::new("Browse...")).clicked();
    if clicked {
        match pick_path(
            tasks,
            window,
            rfd::AsyncFileDialog::new()
                .add_filter("PNG", &["png"])
                .set_file_name("image.png"),
            |dialog| Box::pin(dialog.save_file()),
            |path| Box::new(set_path(path)),
            "where to export the image",
        ) {
            Ok(handle) => *picking_file = Some(handle),
            // Refused only while shutting down.
            Err(error) => errors.report(
                error
                    .context("the file picker could not open")
                    .fix("type the path instead"),
                Some(Location::ExportDialog),
            ),
        }
    }
}
