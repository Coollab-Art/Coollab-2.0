//! The dialog that exports the preview as an image. Its settings outlive it,
//! so the next export starts from the last one, and every change to them is a
//! `commands::image_export_dialog::Set` - the dialog's own widgets included -
//! so a plugin or an agent that sets them sees what the user sees.

mod exists_check;
#[cfg(not(target_arch = "wasm32"))]
mod pick_path;

use crate::command::keymap::Chord;
use crate::command::{Command, CommandId, CommandOutput, CommandQueue, commands};
use crate::command_button::command_button;
use crate::errors::{Errors, Location};
use crate::number_widget::NumberWidget;
use crate::toasts::Toasts;
use crate::widgets::{self, Enabled};
use egui::{Button, Key, Modifiers, RichText, Ui};
use exists_check::ExistsCheck;
use slots::{Domain, DragSpeed};
use std::path::{Path, PathBuf};
use tasks::{TaskEnd, TaskHandle, Tasks};
use utils::{AlreadyExists, ImageSize};
use winit::window::Window;

/// View state of the dialog. Opened by `commands::image_export_dialog::Open`,
/// closed by `Close` or once an export has started.
#[derive(Default)]
pub struct ImageExportDialog {
    open: bool,
    pub settings: ExportSettings,
    /// The OS file picker while it is open: the task awaiting it.
    #[cfg(not(target_arch = "wasm32"))]
    picking_file: Option<TaskHandle<CommandOutput>>,
    /// Whether the file at `settings.path` exists, while the dialog is open.
    exists: Option<ExistsCheck>,
    /// The exports the dialog started, and where each writes, until each
    /// ends: the dialog says how it went, at its own place. Several, since
    /// the dialog can start another while one is still writing.
    exporting: Vec<(TaskHandle<CommandOutput>, PathBuf)>,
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

    /// Keeps the export the dialog started, to report how it ends.
    pub fn follow_export(&mut self, handle: TaskHandle<CommandOutput>, path: PathBuf) {
        self.exporting.push((handle, path));
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_exporting(&self) -> bool {
        !self.exporting.is_empty()
    }

    /// An export that lost the race to a file created since its check
    /// reopens the dialog, whose check now finds the file and offers to
    /// replace it.
    fn report_finished_exports(&mut self, errors: &mut Errors, toasts: &mut Toasts) {
        let mut reopen = false;
        self.exporting.retain(|(handle, path)| {
            let Some(end) = handle.try_end() else {
                return true;
            };
            match end {
                TaskEnd::Done(_) => {
                    toasts.notice(format!("Exported {}", utils::display_filename(path)));
                }
                TaskEnd::Cancelled => {}
                TaskEnd::Failed(error) => {
                    reopen |= error.find::<AlreadyExists>().is_some();
                    errors.report(error, Some(Location::ExportDialog));
                }
            }
            false
        });
        if reopen {
            self.open();
        }
    }

    /// Draws the dialog if it is open. Every change goes to `commands`.
    /// `window` is what the OS file picker is modal to, when there is one.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        window: Option<&Window>,
        commands: &mut CommandQueue,
        tasks: &Tasks,
        errors: &mut Errors,
        toasts: &mut Toasts,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(end) = self.picking_file.as_ref().and_then(TaskHandle::try_end) {
            self.picking_file = None;
            match end {
                TaskEnd::Done(_) | TaskEnd::Cancelled => {}
                TaskEnd::Failed(error) => errors.report(
                    error.context("picking where to export"),
                    Some(Location::ExportDialog),
                ),
            }
        }
        self.report_finished_exports(errors, toasts);
        if !self.open {
            return;
        }
        self.update_exists_check(ctx, tasks, errors);
        let path_exists = self.path_exists();
        let Self {
            settings,
            #[cfg(not(target_arch = "wasm32"))]
            picking_file,
            ..
        } = self;
        let response = egui::Modal::new(egui::Id::unique("image_export_dialog")).show(ctx, |ui| {
            ui.heading("Export image");
            ui.horizontal(|ui| show_size(ui, settings.size, commands));
            ui.horizontal(|ui| {
                show_path(ui, &settings.path, commands);
                #[cfg(not(target_arch = "wasm32"))]
                pick_path::show_browse_button(ui, window, picking_file, tasks, errors);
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
        });
        if response.should_close() {
            commands.push(commands::image_export_dialog::Close);
        }
    }
}

fn show_size(ui: &mut Ui, size: ImageSize, commands: &mut CommandQueue) {
    let mut width = size.width();
    let mut height = size.height();
    // A size below the minimum is not the field's to correct: it clamps only
    // what is typed or dragged (`guidelines/editor.md`).
    #[expect(clippy::unwrap_used, reason = "two finite ends in order")]
    let dimensions =
        Domain::inclusive(f64::from(ImageSize::MIN_DIMENSION), f64::from(u32::MAX)).unwrap();
    let field = |dimension| {
        NumberWidget::new(dimension)
            .speed(DragSpeed::Logarithmic {
                decades_per_cm: 0.1,
            })
            .domain(Some(dimensions))
            .suffix(" px")
            .width(80.0)
    };
    ui.label("Size");
    let width_changed = ui.add(field(&mut width)).changed();
    ui.label("x");
    let height_changed = ui.add(field(&mut height)).changed();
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
    if Chord::logical(Modifiers::NONE, Key::Enter).consume(ui) {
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
