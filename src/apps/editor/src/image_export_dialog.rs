//! The dialog that exports the preview as an image. Its settings outlive it,
//! so the next export starts from the last one, and every change to them is a
//! `commands::image_export_dialog::Set` - the dialog's own widgets included -
//! so a plugin or an agent that sets them sees what the user sees.

use crate::command::{Command, CommandId, CommandQueue, commands};
use crate::command_button::command_button;
use crate::files;
use egui::{Button, Key, Modifiers, RichText, Ui};
use std::path::{Path, PathBuf};
use utils::ImageSize;
use winit::window::Window;

/// View state of the dialog. Opened by `commands::image_export_dialog::Open`,
/// closed by `Close` or once an export succeeds.
#[derive(Default)]
pub struct ImageExportDialog {
    open: bool,
    pub settings: ExportSettings,
    /// The OS file picker while it is open.
    #[cfg(not(target_arch = "wasm32"))]
    picking_file: Option<PickedFile>,
}

/// The OS file picker, on a thread of its own, modal to the editor window.
/// Never on the UI thread: its "replace this file?" prompt is a Win32 dialog
/// box, which Windows only shows once the thread's message queue is empty, and
/// the editor's never is - it stayed invisible and froze the editor
/// (`191-Command Buttons and Key Bindings.md`).
// TODO(Task) a task whose body awaits this future, its result applied on the
// Main lane, rather than a future the dialog polls. Not a Blocking-lane slice:
// `AsyncFileDialog` already runs the dialog on its own thread, and rfd wants
// the dialog *created* on the main thread (its macOS fallback panics elsewhere).
#[cfg(not(target_arch = "wasm32"))]
struct PickedFile {
    future: std::pin::Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>,
    /// Asks for a frame, which polls `future` again: the picker answers
    /// without the editor redrawing for it until then.
    waker: std::task::Waker,
}

#[cfg(not(target_arch = "wasm32"))]
struct RepaintWaker(egui::Context);

#[cfg(not(target_arch = "wasm32"))]
impl std::task::Wake for RepaintWaker {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.request_repaint();
    }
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
    }

    /// Draws the dialog if it is open. Every change goes to `commands`.
    /// `window` is what the OS file picker is modal to, when there is one.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        window: Option<&Window>,
        commands: &mut CommandQueue,
    ) {
        // Whether or not the dialog is still open: the user picked a path.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = self.poll_picked_file() {
            commands.push(set_path(path));
        }
        if !self.open {
            return;
        }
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
                show_browse_button(ui, window, picking_file);
            });
            let replaces = files::exists(&settings.path);
            if replaces {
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
                // something the user was shown first.
                if replaces {
                    show_default_button::<commands::image_export_dialog::Replace>(
                        ui, commands, "Replace",
                    );
                } else {
                    show_default_button::<commands::image_export_dialog::Export>(
                        ui, commands, "Export",
                    );
                }
            });
            // TODO(Editor) a failed export lands in the preview's error, not
            // here, where the user is looking.
        });
        if response.should_close() {
            commands.push(commands::image_export_dialog::Close);
        }
    }

    /// The path the file picker answered with, once it has.
    #[cfg(not(target_arch = "wasm32"))]
    fn poll_picked_file(&mut self) -> Option<PathBuf> {
        let PickedFile { future, waker } = self.picking_file.as_mut()?;
        let std::task::Poll::Ready(picked) = future
            .as_mut()
            .poll(&mut std::task::Context::from_waker(waker))
        else {
            return None;
        };
        self.picking_file = None;
        picked.map(|file| file.path().to_owned())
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
    if ui
        .add(egui::TextEdit::singleline(&mut text).hint_text("image.png"))
        .changed()
    {
        commands.push(set_path(PathBuf::from(text)));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn show_browse_button(ui: &mut Ui, window: Option<&Window>, picking_file: &mut Option<PickedFile>) {
    let clicked = ui
        .add_enabled(picking_file.is_none(), Button::new("Browse..."))
        .clicked();
    if clicked {
        let mut dialog = rfd::AsyncFileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("image.png");
        if let Some(window) = window {
            dialog = dialog.set_parent(window);
        }
        *picking_file = Some(PickedFile {
            future: Box::pin(dialog.save_file()),
            waker: std::sync::Arc::new(RepaintWaker(ui.ctx().clone())).into(),
        });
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
