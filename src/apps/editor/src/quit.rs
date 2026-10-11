//! Closing the editor, as `Tasks::tasks_to_handle_before_quitting` says: the tasks that
//! may be stopped are, the user is asked about what closing would lose, and
//! the ones that must finish (a save) do - with the window already gone, so
//! to the user it closed at once (`192-Task System.md`).

use crate::command::{CommandQueue, commands};
use crate::command_button::command_button;
use egui::{Button, RichText, Ui};
use tasks::{TaskId, Tasks};

/// Where closing the editor stands.
#[derive(Debug, Default)]
pub enum Quit {
    #[default]
    Running,
    /// Waiting for the user to choose, since closing now would lose what
    /// the `OnQuit::Ask` tasks are doing.
    Asking,
    /// Quits once the `OnQuit::Ask` tasks are done, keeping the window up
    /// meanwhile so their progress and failures stay visible.
    WhenDone,
    /// The window is to disappear; the app exits once the tasks that must
    /// finish have.
    Finishing,
}

impl Quit {
    /// Cancels `stopped`, then the app only waits for what must finish.
    pub fn finish(&mut self, tasks: &Tasks, stopped: impl IntoIterator<Item = TaskId>) {
        for id in stopped {
            tasks.cancel(id);
        }
        *self = Quit::Finishing;
    }

    pub fn is_finishing(&self) -> bool {
        matches!(self, Quit::Finishing)
    }

    /// Once a frame: quits for real when `WhenDone` was waiting on tasks that
    /// have all ended.
    pub fn update(&mut self, tasks: &Tasks) {
        if !matches!(self, Quit::WhenDone) {
            return;
        }
        let plan = tasks.tasks_to_handle_before_quitting();
        if plan.ask.is_empty() {
            self.finish(tasks, plan.cancel);
        }
    }

    /// The question, while it is asked, or what quitting waits for. "Keep
    /// working" only closes it: it is this dialog's own state.
    pub fn show_dialog(&mut self, ctx: &egui::Context, tasks: &Tasks, commands: &mut CommandQueue) {
        if !matches!(self, Quit::Asking | Quit::WhenDone) {
            return;
        }
        let waiting = matches!(self, Quit::WhenDone);
        let mut keep_working = false;
        let response = egui::Modal::new(egui::Id::new("quit_dialog")).show(ctx, |ui| {
            if waiting {
                ui.heading("Quitting once these are done");
            } else {
                ui.heading("Quit Coollab?");
                ui.label("Quitting now would lose:");
            }
            show_what_is_lost(ui, tasks);
            ui.separator();
            ui.horizontal(|ui| {
                keep_working = ui.button("Keep working").clicked();
                if !waiting {
                    command_button::<commands::process::QuitWhenDone>(
                        ui,
                        commands,
                        Button::new("Quit when they are done"),
                    );
                }
                command_button::<commands::process::QuitAnyway>(
                    ui,
                    commands,
                    Button::new(if waiting { "Quit now" } else { "Quit anyway" }),
                );
            });
        });
        if keep_working || response.should_close() {
            *self = Quit::Running;
        }
        // The list shrinks as tasks end, which wakes nobody.
        if waiting {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

/// Live, so it shrinks as the tasks end.
fn show_what_is_lost(ui: &mut Ui, tasks: &Tasks) {
    for (_, lost) in tasks.tasks_to_handle_before_quitting().ask {
        ui.label(RichText::new(format!("- {lost}")).color(ui.visuals().warn_fg_color));
    }
}
