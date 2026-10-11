//! The steps of one frame, which a host runs in order: `before_frame`, `ui`,
//! `after_frame`.

use super::EditorState;
use super::graph::{Compiling, RuntimePreview};
use crate::command::server::{Server, ServerRequest};
use crate::command::{
    self, Command, CommandCompletion, CommandContext, PaletteRow, ReportedError, commands, keymap,
    registry,
};
use crate::command_button::command_button;
use crate::debug_options::{self, LOG_RECOMPILES};
use crate::nodes_menu::show_nodes_menu_modal;
use crate::progress_bars::show_progress_bars;
use crate::tabs::TabViewerImpl;
use egui::Button;
use std::time::Duration;
use tasks::{Budget, Lane};
use utils::Result;

/// How much of a frame the Main lane may take. Arbitrary: enough to apply a
/// few results, too little to be felt.
const MAIN_LANE_BUDGET: Duration = Duration::from_millis(2);

impl EditorState {
    /// Brings the graph up to date and renders it, before the UI that
    /// displays the result is built. The graph renders *before* egui so its
    /// texture is ready to be drawn this frame - which is also why the
    /// preview's size is a frame old (see `show_preview`).
    pub fn before_frame(&mut self) {
        // Handed the editor itself: a Main slice applies a task's result
        // (`192-Task System.md`).
        let tasks = self.tasks.clone();
        tasks.poll(Lane::Main, self, Budget::Time(MAIN_LANE_BUDGET));
        self.surface_failed_ui_answers();

        let compile_key = self.compile_key();
        if self.last_compiled != Some(compile_key) {
            if LOG_RECOMPILES.is_on() {
                tracing::info!(
                    "recompiling the preview - changed: {}",
                    compile_key.describe_changes_since(self.last_compiled.as_ref())
                );
            }
            // Recorded before compiling, so a failing graph is not retried
            // every frame: the last good frame stays up with the error over it.
            self.last_compiled = Some(compile_key);
            if let Err(error) = self.start_compile() {
                self.last_error = Some(error);
            }
        }
        self.apply_finished_compile();
        if let Err(error) = self.render_preview() {
            self.last_error = Some(error);
        }
        // After the live frame, so background GPU work queues behind it, one
        // slice per frame.
        self.tasks
            .poll(Lane::Gpu, &mut self.runtime, Budget::Count(1));
        // What the GPU finished, to whoever awaits it: a readback's callback
        // fires from here when the frame submitted nothing.
        if let Err(error) = self.runtime.poll_device() {
            self.last_error = Some(error);
        }
    }

    /// Builds the whole UI for one frame, then runs every command the frame
    /// asked for.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.update_frames_per_second(ui.ctx());

        let dock_state = &mut self.dock_state;
        let nodes_lib = &self.nodes_lib;
        let node_graph = &mut self.node_graph;
        let document = &mut self.document;
        let history = &mut self.history;
        let commands = &mut self.commands;
        let node_ids = &mut self.node_ids;
        let palette = &mut self.palette;
        let image_export_dialog = &mut self.image_export_dialog;
        let dialog_parent = self.dialog_parent.as_deref();
        let debug_menu = &mut self.debug_menu;
        let last_compiled = &mut self.last_compiled;
        let server = self.server.as_ref();
        let requests = &mut self.requests;
        let nodes_menu_request = &mut self.nodes_menu_request;
        let preview = self.preview.as_ref();
        let mut preview_source = RuntimePreview {
            runtime: &mut self.runtime,
            blackboard: &self.blackboard,
            preview,
        };
        let preview_size = &mut self.preview_size;
        let last_error = &mut self.last_error;
        let frames_per_second = self.frames_per_second;
        let compiling_for = self.compiling.as_ref().map(Compiling::age);
        let tasks = &self.tasks;
        let window_captures = &mut self.window_captures;
        let ui_answers = &mut self.ui_answers;
        let ui_automation = &mut self.ui_automation;
        let quit = &mut self.quit;
        egui::Panel::top("menu_bar").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    command_button::<commands::image_export_dialog::Open>(
                        ui,
                        commands,
                        Button::new("Export image..."),
                    );
                });
                ui.menu_button("Edit", |ui| {
                    command_button::<commands::history::Undo>(ui, commands, Button::new("Undo"));
                    command_button::<commands::history::Redo>(ui, commands, Button::new("Redo"));
                });
                debug_menu.show(ui, commands);
            });
        });
        debug_options::show_debug_views(ui.ctx(), commands, tasks);
        show_progress_bars(ui, tasks, commands);

        let style = egui_dock::Style::from_egui(ui.style());
        let mut viewer = TabViewerImpl {
            nodes_lib,
            node_graph,
            document,
            commands,
            preview,
            preview_size,
            last_error: last_error.as_ref(),
            frames_per_second,
            compiling_for,
        };
        egui_dock::DockArea::new(dock_state)
            .style(style)
            .show_inside(ui, &mut viewer);

        // Outside the dock, so it is centred on the screen and lives on the
        // top layer rather than inside the canvas's transformed sublayer.
        show_nodes_menu_modal(ui.ctx(), nodes_lib, nodes_menu_request, commands);
        image_export_dialog.show(ui.ctx(), dialog_parent, commands, tasks);
        quit.update(tasks);
        quit.show_dialog(ui.ctx(), tasks, commands);
        keymap::issue_shortcut_commands(ui, commands);
        node_graph.issue_nudge_commands(ui, commands);

        if palette.is_open() {
            // Each row is judged against the editor as it stands, with
            // its own `Ui` so the palette can be drawn with this one.
            let mut judging_ui = ui.new_child(egui::UiBuilder::new().invisible());
            let ctx = CommandContext::new(
                document,
                nodes_lib,
                node_graph,
                nodes_menu_request,
                palette,
                image_export_dialog,
                node_ids,
                &mut preview_source,
                quit,
                server.map(Server::info),
                tasks,
                last_error.as_ref().map(ReportedError::of),
                &mut judging_ui,
                history,
            );
            let rows = commands::palette_commands()
                .into_iter()
                .map(|command| PaletteRow {
                    availability: command.availability(&ctx),
                    command,
                })
                .collect();
            let CommandContext { palette, .. } = ctx;
            palette.show(ui.ctx(), rows, commands);
        }

        // Everything the frame asked for - by the UI, then by clients over
        // HTTP - run now that the widgets are built. Inside the egui
        // closure because a command may need the `Ui`, to measure a node
        // before placing it.
        let mut ctx = CommandContext::new(
            document,
            nodes_lib,
            node_graph,
            nodes_menu_request,
            palette,
            image_export_dialog,
            node_ids,
            &mut preview_source,
            quit,
            server.map(Server::info),
            tasks,
            last_error.as_ref().map(ReportedError::of),
            ui,
            history,
        );
        for command in commands.drain() {
            match execute_and_publish(command, &mut ctx, server) {
                Ok(CommandCompletion::Done(_)) => {}
                // Kept for its error, which nobody else would read.
                Ok(CommandCompletion::Pending(handle)) => ui_answers.push(handle),
                Ok(CommandCompletion::Unavailable { reason }) => {
                    tracing::info!("command not run: {reason}");
                }
                Err(error) => *last_error = Some(error),
            }
        }
        for (command, reply) in requests.drain(..) {
            reply.send(execute_and_publish(command, &mut ctx, server));
        }
        if let Some(server) = server {
            answer_server_requests(server, &mut ctx);
        }
        window_captures.append(&mut ctx.window_captures);
        ui_automation.asked(std::mem::take(&mut ctx.ui_tree_requests));
        if ctx.recompile_requested {
            *last_compiled = None;
        }
    }

    /// Once the frame has run.
    pub fn after_frame(&mut self) {
        self.save_debug_options_if_changed();
        self.answer_ui_tree_requests();
    }

    /// A command the UI issued answers later through a task; a failure is
    /// shown where every other command's is.
    fn surface_failed_ui_answers(&mut self) {
        let mut failed = None;
        self.ui_answers.retain(|handle| match handle.try_output() {
            None => true,
            Some(Ok(_)) => false,
            Some(Err(error)) => {
                if !tasks::is_cancelled(&error) {
                    failed = Some(error);
                }
                false
            }
        });
        if let Some(error) = failed {
            self.last_error = Some(error);
        }
    }

    fn save_debug_options_if_changed(&mut self) {
        let options_on = debug_options::options_on();
        if options_on == self.saved_debug_options {
            return;
        }
        // Recorded even when saving fails, so the error is logged once
        // rather than every frame.
        self.saved_debug_options = options_on;
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(error) = self.debug_options_saver.arm() {
            tracing::error!("the debug options cannot be saved: {error}");
        }
    }

    fn update_frames_per_second(&mut self, ctx: &egui::Context) {
        const SMOOTHING: f32 = 0.05;

        // `stable_dt` rather than `unstable_dt`: it ignores the outliers a
        // window manager throws in, which are not what the user is measuring.
        let delta_time_in_seconds = ctx.input(|input| input.stable_dt);
        if delta_time_in_seconds <= 0.0 {
            return;
        }
        let measured = 1.0 / delta_time_in_seconds;
        self.frames_per_second += (measured - self.frames_per_second) * SMOOTHING;
    }
}

/// Runs one top-level command and tells every `GET /events` subscriber about
/// it - the UI's and a client's alike, so the stream is the whole session.
fn execute_and_publish(
    command: Box<dyn Command>,
    ctx: &mut CommandContext,
    server: Option<&Server>,
) -> Result<CommandCompletion> {
    let name = command.display_name();
    let outcome = command::execute(command, ctx);
    if let Some(server) = server {
        server.publish(&serde_json::json!({
            "command": name,
            "status": match &outcome {
                Ok(CommandCompletion::Done(_)) => "done",
                Ok(CommandCompletion::Pending(_)) => "pending",
                Ok(CommandCompletion::Unavailable { .. }) => "unavailable",
                Err(_) => "error",
            },
            // The task that answers a pending call, to follow in the stream.
            "task": match &outcome {
                Ok(CommandCompletion::Pending(handle)) => Some(handle.id().0),
                _ => None,
            },
        }));
    }
    outcome
}

/// Runs what clients asked over HTTP since last frame and answers each. A
/// pending answer is awaited on the server's side, not here.
fn answer_server_requests(server: &Server, ctx: &mut CommandContext) {
    for ServerRequest { call, reply } in server.take_requests() {
        reply.send(
            registry::parse(call)
                .and_then(|command| execute_and_publish(command, ctx, Some(server))),
        );
    }
}
