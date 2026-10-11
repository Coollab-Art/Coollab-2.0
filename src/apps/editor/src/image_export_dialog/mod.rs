//! The dialog that exports the preview as an image. Its settings outlive it,
//! so the next export starts from the last one, and every change to them is a
//! `commands::image_export_dialog::Set` - the dialog's own widgets included -
//! so a plugin or an agent that sets them sees what the user sees.

mod exists_check;
#[cfg(not(target_arch = "wasm32"))]
mod pick_path;

use crate::command::{Command, CommandId, CommandQueue, commands};
use crate::command_button::command_button;
use crate::widgets::{self, Enabled};
use egui::{Button, Key, Modifiers, RichText, Ui};
use exists_check::ExistsCheck;
use std::path::{Path, PathBuf};
use tasks::{TaskHandle, Tasks};
use utils::ImageSize;
use winit::window::Window;

/// View state of the dialog. Opened by `commands::image_export_dialog::Open`,
/// closed by `Close` or once an export has started.
#[derive(Default)]
pub struct ImageExportDialog {
    open: bool,
    pub settings: ExportSettings,
    /// The OS file picker while it is open: the task awaiting it.
    #[cfg(not(target_arch = "wasm32"))]
    picking_file: Option<TaskHandle<()>>,
    /// Whether the file at `settings.path` exists, while the dialog is open.
    exists: Option<ExistsCheck>,
}

// TODO(Editor) probably belongs in the project file once projects are saved,
// so a reopened project exports at the same size and path again.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportSettings {
    pub size: ImageSize,
    /// Empty until the user picks one.
    pub path: PathBuf,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            size: ImageSize::FULL_HD,
            path: PathBuf::new(),
        }
    }
}

impl ImageExportDialog {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.exists = None;
    }

    /// Draws the dialog if it is open. Every change goes to `commands`.
    /// `window` is what the OS file picker is modal to, when there is one.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        window: Option<&Window>,
        commands: &mut CommandQueue,
        tasks: &Tasks,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        if self
            .picking_file
            .as_ref()
            .is_some_and(TaskHandle::is_finished)
        {
            self.picking_file = None;
        }
        if !self.open {
            return;
        }
        self.update_exists_check(ctx, tasks);
        let path_exists = self.path_exists();
        let Self {
            settings,
            #[cfg(not(target_arch = "wasm32"))]
            picking_file,
            ..
        } = self;
        let response = egui::Modal::new(egui::Id::new("image_export_dialog")).show(ctx, |ui| {
            ui.heading("Export image");
            ui.horizontal(|ui| show_size(ui, settings.size, commands));
            ui.horizontal(|ui| {
                show_path(ui, &settings.path, commands);
                #[cfg(not(target_arch = "wasm32"))]
                pick_path::show_browse_button(ui, window, picking_file, tasks);
            });
            if path_exists == Some(true) {
                ui.label(
                    RichText::new("This file exists and will be replaced.")
                        .color(ui.visuals().warn_fg_color),
                );
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    commands.push(commands::image_export_dialog::Close);
                }
                // Follows the warning above, so replacing a file is always
                // something the user was shown first - and nothing is
                // offered until it is known which of the two it is.
                match path_exists {
                    Some(true) => show_default_button::<
                        commands::image_export_dialog::ExportAndOverwrite,
                    >(ui, commands, "Replace"),
                    Some(false) => show_default_button::<commands::image_export_dialog::Export>(
                        ui, commands, "Export",
                    ),
                    None => {
                        let why = if settings.path.as_os_str().is_empty() {
                            "Choose the file to export to first."
                        } else {
                            "Checking whether this file already exists..."
                        };
                        widgets::add_enabled(
                            ui,
                            Enabled::No {
                                why: why.to_owned(),
                            },
                            Button::new("Export").selected(true),
                        );
                    }
                }
            });
            // TODO(Editor) a failed export lands in the preview's error, not
            // here, where the user is looking.
        });
        if response.should_close() {
            commands.push(commands::image_export_dialog::Close);
        }
    }
}

fn show_size(ui: &mut Ui, size: ImageSize, commands: &mut CommandQueue) {
    let mut width = size.width();
    let mut height = size.height();
    ui.label("Size");
    let width_changed = ui
        .add(egui::DragValue::new(&mut width).range(ImageSize::MIN_DIMENSION..=u32::MAX))
        .changed();
    ui.label("x");
    let height_changed = ui
        .add(egui::DragValue::new(&mut height).range(ImageSize::MIN_DIMENSION..=u32::MAX))
        .changed();
    if width_changed || height_changed {
        commands.push(commands::image_export_dialog::Set {
            width: width_changed.then_some(width),
            height: height_changed.then_some(height),
            path: None,
        });
    }
}

fn show_path(ui: &mut Ui, path: &Path, commands: &mut CommandQueue) {
    ui.label("File");
    let mut text = path.display().to_string();
    if widgets::text_field(ui, egui::TextEdit::singleline(&mut text), "image.png").changed() {
        commands.push(set_path(PathBuf::from(text)));
    }
}

/// The button Enter presses, highlighted as such.
fn show_default_button<C: Command + CommandId + Default + 'static>(
    ui: &mut Ui,
    commands: &mut CommandQueue,
    label: &str,
) {
    command_button::<C>(ui, commands, Button::new(label).selected(true));
    if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter)) {
        commands.push(C::default());
    }
}

fn set_path(path: PathBuf) -> commands::image_export_dialog::Set {
    commands::image_export_dialog::Set {
        width: None,
        height: None,
        path: Some(path),
    }
}
