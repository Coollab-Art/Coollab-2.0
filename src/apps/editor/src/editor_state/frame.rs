//! The steps of one frame, which a host runs in order: `before_frame`, `ui`,
//! `after_frame`.

use super::EditorState;
use super::dispatch::{answer_server_requests, execute_and_publish};
use super::graph::{Compiling, RuntimePreview, node_of};
use crate::audio_window::show_audio_window;
use crate::cleanup_prompt::show_cleanup_prompt;
use crate::command::server::Server;
use crate::command::{
    CommandCompletion, CommandContext, CommandQueue, PaletteRow, Refusal, commands, keymap,
};
use crate::command_button::command_button;
use crate::conflicts_window::show_conflicts_window;
use crate::controller_widgets::MappingContext;
use crate::controllers::commands_from_controls;
use crate::controllers_window::{show_controllers_window, show_view_menu, show_virtual_controller};
use crate::debug_options::{
    self, FAULT_AUDIO_DEVICE, FAULT_RENDER, FAULT_RENDER_WARNING, LOG_RECOMPILES,
};
use crate::document::NodeId;
use crate::errors::{Location, StatusKey, show_errors_menu, show_errors_window};
use crate::feedback::{Draft, FeedbackKind, show_about_window, show_feedback_dialog};
use crate::frame_times::{
    Freeze, FreezeCause, Phase, PhaseTimer, UiFroze, WindowPresence, thread_cpu_time,
};
use crate::import_prompt::show_large_import_prompt;
use crate::interact_cursor::point_at_clickable;
use crate::mappable_value::ValueSources;
use crate::node_graph::PerformanceBadges;
use crate::nodes_menu::show_nodes_menu_modal;
use crate::performance_report::{LONGEST_RECORDING, PerformanceBundle, PerformanceRecording};
use crate::preview::Busy;
use crate::progress_bars::show_progress_bars;
use crate::project::{Project, Projects};
use crate::settings::Settings;
use crate::slow_preview::{PreviewFrame, SlowPreviewChange};
use crate::switchers_shown::SwitchersShown;
use crate::tabs::TabViewerImpl;
use crate::theme;
use crate::toasts::show_toasts;
use crate::whos_here::show_whos_here;
use egui::{Align, Button, Context, Layout, MenuBar, Panel, RichText, Ui, UiBuilder};
use machine_info::Bottleneck;
use runtime::Simulation;
use std::mem::take;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tasks::{Budget, Lane, TaskEnd};
use utils::{Error, display_filename, internal_error, unsupported_error, user_error};
use web_time::Instant;

/// How much of a frame the Main lane may take. Arbitrary: enough to apply a
/// few results, too little to be felt.
const MAIN_LANE_BUDGET: Duration = Duration::from_millis(2);

/// A compile or a load shorter than this shows no spinner, so a quick edit
/// doesn't flicker one.
const SPINNER_DELAY: Duration = Duration::from_millis(200);

/// How often an idle editor runs a frame to judge a pending freeze: as often as the watchdog
/// samples the machine's load.
#[cfg(not(target_arch = "wasm32"))]
const PENDING_FREEZES_JUDGED_EVERY: Duration = crate::freeze_watchdog::CHECK_EVERY;
/// In a browser, no load is sampled: only the preview's GPU times are waited for.
#[cfg(target_arch = "wasm32")]
const PENDING_FREEZES_JUDGED_EVERY: Duration = Duration::from_millis(500);

impl EditorState {
    /// Brings the graph up to date and renders it, before the UI that
    /// displays the result is built. The graph renders *before* egui so its
    /// texture is ready to be drawn this frame - which is also why the
    /// preview's size is a frame old (see `show_preview`).
    ///
    /// `window` is where the host's window is, which tells a freeze of ours
    /// from the OS throttling an app in the background.
    #[tracing::instrument(skip_all)]
    pub fn before_frame(&mut self, window: WindowPresence) {
        let began = Instant::now();
        self.frame_times
            .begin_frame(began, thread_cpu_time(), window);
        self.report_freezes(began);
        self.before_frame_work();
        // The frame began with this one: what its phases took so far is what the work timed apart.
        let timed_apart = self.frame_times.current_frame_total();
        self.frame_times.add_phase_time(
            Phase::BeforeFrame,
            began.elapsed().saturating_sub(timed_apart),
        );
    }

    /// A part of the frame its host runs, outside the editor's own, begins: ended by
    /// [`Self::end_phase`].
    pub fn begin_phase(&self, phase: Phase) -> PhaseTimer {
        self.frame_times.begin_phase(phase)
    }

    pub fn end_phase(&mut self, timer: PhaseTimer) {
        self.frame_times.end_phase(timer);
    }

    fn report_freezes(&mut self, now: Instant) {
        let preview_profile = &self.preview_profile;
        let judged = self.frame_times.judge_pending_freezes(
            |started, ended| preview_profile.slowest_frame_over(started, ended),
            now,
        );
        for freeze in judged {
            self.report_freeze(&freeze, now);
        }
    }

    /// A freeze of ours is an internal error naming what took the time, the
    /// frames before it in the log, which the error's report sends - once a
    /// session for each culprit and cause, the others only logged. One the
    /// machine most likely caused - the window in the background, other apps
    /// filling it - is never reported, only logged; and the user is told
    /// when their machine paused Coollab long enough to feel.
    fn report_freeze(&mut self, freeze: &Freeze, now: Instant) {
        let frame = &freeze.frame;
        if let Some(likely) = freeze.cause.not_ours_because() {
            let message = format!(
                "a frame took {:.1} s, in {}, while the window was {:?}, and {}: not reported, most likely {likely}",
                frame.total().as_secs_f64(),
                frame.describe_culprit(),
                frame.window,
                freeze.describe_circumstances()
            );
            // In every log when the user felt it, for whoever reads a report
            // later; the shorter ones, frequent on a loaded machine, only in
            // a verbose one.
            if freeze.was_felt() {
                tracing::info!(target: "coollab::freeze", "{message}")
            } else {
                tracing::debug!(target: "coollab::freeze", "{message}")
            }
            self.tell_the_machine_paused_us(freeze, now);
            return;
        }
        let waited = match freeze.cause {
            FreezeCause::Work | FreezeCause::BackFromUnseen => "",
            FreezeCause::WaitWhileWatched
            | FreezeCause::WaitInBackground
            | FreezeCause::WaitWhileMachineBusy(_)
            | FreezeCause::WaitBehindPreview => ", waiting",
        };
        let error = internal_error!(
            "the UI froze for {:.1} s, in {}{waited}: {}",
            frame.total().as_secs_f64(),
            frame.describe_culprit(),
            freeze.describe_circumstances()
        )
        .attach(UiFroze);
        if self.frame_times.claim_first_report(freeze) {
            let frames = serde_json::to_string(&self.frame_times.summary(freeze.ended))
                .unwrap_or_else(|error| format!("<not serialized: {error}>"));
            tracing::info!(
                target: "coollab::freeze",
                "the editor's frames before the freeze: {frames}"
            );
            // TODO(Profiling) log what the UI thread ran in the frozen frame, which call in a phase
            // waited: an always-on flight recording of its scopes did it in b40b498cb, dropped for its
            // allocations (~2 a span) until a span's scope is recorded without any (`372-Freeze Reports.md`).
            self.errors.report(error, None);
        } else {
            tracing::info!(
                target: "coollab::freeze",
                "{error}: not reported, one like it already was this session"
            );
        }
    }

    /// When other apps filling their machine paused Coollab, tells the user,
    /// and what may help: they saw it stall, and would blame Coollab
    /// otherwise.
    fn tell_the_machine_paused_us(&mut self, freeze: &Freeze, now: Instant) {
        let FreezeCause::WaitWhileMachineBusy(bottleneck) = freeze.cause else {
            return;
        };
        if !self.frame_times.claim_machine_notice(freeze, now) {
            return;
        }
        let why = match bottleneck {
            Bottleneck::Memory => "your computer is short of memory. Closing other apps may help",
            Bottleneck::Cpu => {
                "other apps keep your computer's processor busy. Closing some may help"
            }
        };
        self.toasts.notice(format!(
            "Coollab paused for {:.1} s: {why}.",
            freeze.frame.total().as_secs_f64()
        ));
    }
    /// [`Self::before_frame`]'s work. The task slices and the steps run [`Self::in_phase`] are
    /// timed apart, as phases of their own, so that a freeze names the one that waited.
    fn before_frame_work(&mut self) {
        // Handed the editor itself: a Main slice applies a task's result
        // (`192-Task System.md`).
        let tasks = self.tasks.clone();
        self.frame_times.enter(Phase::TaskSlices);
        let main_lane = tasks.poll(Lane::Main, self, Budget::Time(MAIN_LANE_BUDGET));
        self.frame_times.enter(Phase::BeforeFrame);
        self.frame_times.add_task_slices(main_lane.ran);
        self.surface_failed_ui_answers();
        self.surface_unread_task_failures();
        #[cfg(not(target_arch = "wasm32"))]
        for event in self.library_events.take() {
            self.errors.library_event(
                event.level,
                &event.target,
                &event.message,
                debug_options::LOG_TOAST_WARNINGS.is_on(),
            );
        }

        let now = self.tasks.now();
        if self
            .scope_recordings
            .performance_recording
            .as_ref()
            .is_some_and(|recording| recording.has_reached_longest_recording(now))
        {
            self.push_command(commands::profiler::StopPerformanceReport);
        }
        self.refresh_frame_budget();
        self.resource_monitor.sample_if_due(
            &self.gpu_lane.runtime,
            debug_options::RUNTIME_RESOURCES.is_on(),
        );
        self.refresh_project_watch();
        if self.quit.is_finishing() {
            self.end_session();
        }
        self.refresh_origins();
        self.bring_in_asset_files();
        self.show_interface_failures();
        self.show_default_failures();
        let previewed = self.previewed();
        let compile_key = self.compile_key(previewed);
        self.bringing_in_assets
            .retain(|(_, bring_in)| !bring_in.is_finished());
        if self.last_compiled != Some(compile_key)
            && self.bringing_in_assets.is_empty()
            && !self.compile_waits(previewed)
        {
            if LOG_RECOMPILES.is_on() {
                tracing::info!(
                    "recompiling the preview - changed: {}",
                    compile_key.describe_changes_since(self.last_compiled.as_ref())
                );
            }
            // Recorded before compiling, so a failing graph is not retried
            // every frame: the last good frame stays up with the error over it.
            self.last_compiled = Some(compile_key);
            self.start_compile(previewed, compile_key.debug_options);
        }
        self.in_phase(Phase::ApplyCompile, Self::apply_finished_compile);
        // The document's values reach the simulation even in a frame that
        // renders nothing: its next step applies them.
        self.project_authored_document();
        // Every simulation it drives steps on the frame's clock, whether or not one renders, at
        // the speed the document says, which an undo or a collaborator may have changed.
        // A file playing moves it by the time heard.
        self.advance_preview_clock();
        // A frame the GPU is behind on submits nothing (`FramesInFlight`,
        // report `2026-12-09-edeca033`). Polled first, to see the last
        // frame's end: the poll below reports a failure.
        let _ = self.in_phase(Phase::PollDevice, |editor| {
            editor.gpu_lane.runtime.poll_device()
        });
        let gpu_has_room = self.frames_in_flight.has_room(self.gpu_lane.runtime.gpu());
        if gpu_has_room {
            let rendered = self.in_phase(Phase::RenderPreview, Self::render_preview);
            let rendered = debug_options::or_pretend(&FAULT_RENDER, rendered, || {
                internal_error!("a pretend render error, from the Debug menu")
            });
            // Located on the UiNode whose call failed, as a compile error is.
            match rendered {
                Ok(()) => self.errors.clear_status(&StatusKey::Render),
                Err(error) => {
                    let location = node_of(&error, &self.simulated_node_ids)
                        .map(|node| Location::Nodes(vec![node]));
                    self.errors.set_status(StatusKey::Render, error, location);
                }
            }
            self.in_phase(Phase::WidgetRenders, |editor| {
                editor.update_widget_renders();
                editor.update_thumbnails();
            });
        }
        self.update_slow_preview_status();
        let warnings = self
            .gpu_lane
            .preview
            .simulation()
            .map(Simulation::warnings)
            .unwrap_or_default();
        let located: Vec<NodeId> = (warnings.iter())
            .filter_map(|warning| node_of(warning, &self.simulated_node_ids))
            .collect();
        let warning = Error::merged("the preview renders with warnings", warnings);
        let warning =
            debug_options::or_pretend(&FAULT_RENDER_WARNING, warning.map_or(Ok(()), Err), || {
                unsupported_error!(
                    "a pretend unsupported feature, from the Debug menu: the render is degraded"
                )
            });
        match warning {
            Ok(()) => self.errors.clear_status(&StatusKey::RenderWarning),
            Err(warning) => {
                let location = (!located.is_empty()).then_some(Location::Nodes(located));
                self.errors
                    .set_status(StatusKey::RenderWarning, warning, location);
            }
        }
        // After the live frame, so background GPU work queues behind it, one
        // slice per frame.
        if gpu_has_room {
            self.frame_times.enter(Phase::TaskSlices);
            let gpu_lane = self
                .tasks
                .poll(Lane::Gpu, &mut self.gpu_lane, Budget::Count(1));
            self.frame_times.enter(Phase::BeforeFrame);
            self.frame_times.add_task_slices(gpu_lane.ran);
            self.frames_in_flight.end_frame(self.gpu_lane.runtime.gpu());
        }
        // What the GPU finished, to whoever awaits it: a readback's callback
        // fires from here when the frame submitted nothing.
        let polled = self.in_phase(Phase::PollDevice, |editor| {
            editor.gpu_lane.runtime.poll_device()
        });
        self.errors.set_status_from(StatusKey::GpuDevice, polled);
        match &self.preview_gpu_crash {
            Some(crash) => {
                let resume = Some(Location::PausedPreview);
                self.errors
                    .set_status(StatusKey::GpuCrash, crash.clone(), resume);
            }
            None => self.errors.clear_status(&StatusKey::GpuCrash),
        }
        self.keep_audio_input_open();
        let (audio, audio_file) = self.audio_problems();
        let audio = debug_options::or_pretend(&FAULT_AUDIO_DEVICE, audio, || {
            user_error!("the audio device can't be opened (pretend, from the Debug menu)")
                .fix("turn off Fault: Audio device in the Debug menu")
        });
        self.errors.set_status_from(StatusKey::AudioDevice, audio);
        self.errors
            .set_status_from(StatusKey::AudioFile, audio_file);
    }

    /// Runs `work` timed as `phase`, then goes back to [`Phase::BeforeFrame`].
    fn in_phase<T>(&mut self, phase: Phase, work: impl FnOnce(&mut Self) -> T) -> T {
        let timer = self.frame_times.begin_phase(phase);
        let result = work(self);
        self.frame_times.end_phase(timer);
        self.frame_times.enter(Phase::BeforeFrame);
        result
    }

    /// Builds the whole UI for one frame, then runs every command the frame
    /// asked for.
    #[tracing::instrument(skip_all)]
    pub fn ui(&mut self, ui: &mut Ui) {
        let timer = self.frame_times.begin_phase(Phase::Ui);
        self.ui_untimed(ui);
        self.frame_times.end_phase(timer);
    }

    fn ui_untimed(&mut self, ui: &mut Ui) {
        let chosen = self.settings.theme();
        if self.applied_theme != Some(chosen) {
            theme::apply(ui.ctx(), chosen);
            self.node_graph.set_theme(chosen);
            self.applied_theme = Some(chosen);
        }
        // Before any widget, so one setting a cursor of its own replaces the hand.
        point_at_clickable(ui.ctx());
        // An idle editor runs no frame: a freeze waiting for the preview's GPU times, or for the
        // machine's load to be sampled, needs one to be judged.
        if self.frame_times.has_pending_freezes() {
            ui.ctx().request_repaint_after(PENDING_FREEZES_JUDGED_EVERY);
        }
        if let Some(recording) = &self.scope_recordings.performance_recording {
            // An idle editor runs no frame: its countdown and its stop need one.
            let time_left = recording.time_left(self.tasks.now());
            ui.ctx()
                .request_repaint_after(time_left.min(Duration::from_secs(1)));
        }
        let dock_state = &mut self.dock_state;
        let scene_library = &self.scene_library;
        let node_graph = &mut self.node_graph;
        let document = &mut self.document;
        let history = &mut self.history;
        let projects = &mut self.projects;
        let origins = &self.origins;
        let commands = &mut self.commands;
        let node_ids = &mut self.node_ids;
        let palette = &mut self.palette;
        let image_export_dialog = &mut self.image_export_dialog;
        let dialog_parent = self.window.as_deref();
        let debug_menu = &mut self.debug_menu;
        let last_compiled = &mut self.last_compiled;
        let server = self.server.as_ref();
        let requests = &mut self.requests;
        let nodes_menu_request = &mut self.nodes_menu_request;
        let preview_texture = self.preview_texture.as_ref();
        let heard_at_in_nanoseconds = (self.gpu_lane.clock.current()).current_time_in_nanoseconds;
        let switchers_shown = SwitchersShown::of(self.gpu_lane.preview.simulation());
        let mut preview_source = RuntimePreview {
            runtime: &mut self.gpu_lane.runtime,
            preview_texture,
            values: self.gpu_lane.preview.simulation().map(Simulation::values),
            clock: &mut self.gpu_lane.clock,
            gpu_crash: &mut self.preview_gpu_crash,
            switchers_shown: &switchers_shown,
        };
        let preview_values = preview_source.values;
        let preview_size = &mut self.preview_size;
        let widget_renders = &mut self.widget_renders;
        let thumbnails = &mut self.thumbnails;
        let bake_decisions = &self.preview_bake_decisions;
        let errors = &mut self.errors;
        let toasts = &mut self.toasts;
        let frames_per_second = self.frame_times.frames_per_second() as f32;
        let busy = spinner(
            ui.ctx(),
            self.compiling.as_ref().map(Compiling::age),
            self.preview_loading_since.map(|since| since.elapsed()),
        );
        let tasks = &self.tasks;
        let window_captures = &mut self.window_captures;
        let ui_answers = &mut self.ui_answers;
        let ui_automation = &mut self.ui_automation;
        let quit = &mut self.quit;
        let feedback = &mut self.feedback;
        let large_import = &mut self.large_import;
        let cleanup = &mut self.cleanup;
        let settings = &mut self.settings;
        let log = self.log.as_ref();
        let scope_recordings = &mut self.scope_recordings;
        let resource_monitor = &self.resource_monitor;
        let preview_profile = &self.preview_profile;
        let frame_times = &self.frame_times;
        let show_performance = settings.show_performance();
        let performance_badges = show_performance.then_some(PerformanceBadges {
            profile: preview_profile,
            frame_budget: self.frame_budget.per_frame,
        });
        let preview_captures = &mut self.preview_captures;
        let command_log = &mut self.command_log;
        let controllers = &mut self.controllers;
        Panel::top("menu_bar").show(ui, |ui| {
            MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    show_file_menu(ui, commands, projects, settings)
                });
                ui.menu_button("View", |ui| show_view_menu(ui, commands, controllers));
                ui.menu_button("Help", |ui| {
                    show_help_menu(
                        ui,
                        commands,
                        scope_recordings.performance_recording.as_ref(),
                        tasks.now(),
                    )
                });
                if let Some(project) = &projects.current {
                    ui.label(RichText::new(project.name()).weak());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    debug_menu.show(ui, commands);
                    show_errors_menu(ui, errors);
                    if let Some(project) = &projects.current {
                        show_whos_here(ui, project.session(), document);
                    }
                    // Always in sight, for whatever the user wants to tell us.
                    if ui.button("💬 Feedback").clicked() {
                        commands.push(open_feedback(FeedbackKind::Feedback));
                    }
                    // In sight while it records: the user may forget it, or
                    // want it to stop sooner.
                    if let Some(recording) = &scope_recordings.performance_recording {
                        let stop = ui
                            .button(format!(
                                "⏺ Recording a performance report ({} s) - Stop",
                                recording.seconds_left(tasks.now())
                            ))
                            .on_hover_text("Stops it, and opens the bug report to send it with");
                        if stop.clicked() {
                            commands.push(commands::profiler::StopPerformanceReport);
                        }
                    }
                });
            });
        });
        debug_options::show_debug_views(
            ui.ctx(),
            commands,
            tasks,
            scope_recordings,
            resource_monitor,
            preview_profile,
            frame_times,
            document,
            preview_values,
            bake_decisions,
        );
        show_progress_bars(ui, tasks, commands);
        show_errors_window(ui.ctx(), errors, commands);
        if let Some(server) = server
            && let Some(error) = server.take_failure()
        {
            errors.set_status(
                StatusKey::HttpServer,
                error.fix("restart the editor to drive it over HTTP again"),
                None,
            );
        }

        // What the preview shows read once, before the frame's commands move it.
        let mapping = MappingContext {
            sources: ValueSources::of(document, preview_source.clock),
            controllers,
        };
        let style = egui_dock::Style::from_egui(ui.style());
        let mut viewer = TabViewerImpl {
            node_graph,
            mapping,
            library: scene_library,
            commands,
            preview_texture,
            preview_size,
            widget_renders,
            bake_decisions,
            errors,
            origins,
            frames_per_second,
            busy,
            performance_badges,
            switchers_shown: &switchers_shown,
            thumbnails,
        };
        egui_dock::DockArea::new(dock_state)
            .style(style)
            .show_inside(ui, &mut viewer);
        for report in errors.take_new_reports() {
            toasts.error(report);
        }
        show_toasts(ui, toasts, commands, tasks);

        // Outside the dock, so it is centred on the screen and lives on the
        // top layer rather than inside the canvas's transformed sublayer.
        show_nodes_menu_modal(
            ui.ctx(),
            scene_library,
            document,
            nodes_menu_request,
            commands,
            settings.theme(),
        );
        image_export_dialog.show(ui.ctx(), dialog_parent, commands, tasks, errors, toasts);
        show_feedback_dialog(
            ui.ctx(),
            &mut feedback.dialog,
            log.is_some(),
            feedback.performance_bundle.as_deref(),
            commands,
        );
        if let Some(project) = &projects.current {
            show_conflicts_window(ui.ctx(), document, project.session(), commands);
        }
        show_controllers_window(ui.ctx(), mapping, commands);
        show_virtual_controller(ui.ctx(), document, controllers, commands);
        show_audio_window(
            ui.ctx(),
            controllers,
            &settings.machine.audio_input,
            document,
            heard_at_in_nanoseconds,
            commands,
        );
        show_cleanup_prompt(
            ui.ctx(),
            cleanup,
            document,
            node_graph.shown_scene(document),
            commands,
        );
        show_large_import_prompt(
            ui.ctx(),
            large_import,
            settings.import_ask_above_in_megabytes(),
            commands,
        );
        show_about_window(ui.ctx(), &mut feedback.about);
        quit.update(tasks);
        quit.show_dialog(ui.ctx(), tasks, commands);
        keymap::issue_shortcut_commands(ui, commands);
        node_graph.issue_nudge_commands(ui, document, commands);
        node_graph.issue_view_commands(ui, document, commands);
        node_graph.issue_clipboard_commands(ui, document, commands);
        node_graph.issue_drop_commands(ui, document, commands);

        if palette.is_open() {
            // Each row is judged against the editor as it stands, with
            // its own `Ui` so the palette can be drawn with this one.
            let mut judging_ui = ui.new_child(UiBuilder::new().invisible());
            let ctx = CommandContext::new(
                document,
                scene_library,
                node_graph,
                nodes_menu_request,
                palette,
                image_export_dialog,
                node_ids,
                &mut preview_source,
                quit,
                feedback,
                settings,
                server.map(Server::info),
                tasks,
                errors,
                toasts,
                log,
                scope_recordings,
                resource_monitor,
                preview_profile,
                frame_times,
                &mut judging_ui,
                projects,
                origins,
                dialog_parent,
                controllers,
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
        // closure because a command may need the `Ui`, to measure a UiNode
        // before placing it.
        let mut ctx = CommandContext::new(
            document,
            scene_library,
            node_graph,
            nodes_menu_request,
            palette,
            image_export_dialog,
            node_ids,
            &mut preview_source,
            quit,
            feedback,
            settings,
            server.map(Server::info),
            tasks,
            errors,
            toasts,
            log,
            scope_recordings,
            resource_monitor,
            preview_profile,
            frame_times,
            ui,
            projects,
            origins,
            dialog_parent,
            controllers,
            history,
        );
        let mut run_from_ui = |command, ctx: &mut CommandContext| {
            match execute_and_publish(command, None, "ui", ctx, server, command_log) {
                Ok(CommandCompletion::Done(_)) => {}
                // Kept for its error, which nobody else would read.
                Ok(CommandCompletion::Pending(handle)) => ui_answers.push(handle),
                Ok(CommandCompletion::Unavailable { reason, refusal }) => match refusal {
                    Refusal::Blocked => ctx.toasts.notice(format!("Not run: {reason}")),
                    // An empty undo stack: the user expects no feedback.
                    Refusal::NothingToDo => {}
                },
                Err(error) => ctx.errors.report(error, None),
            }
        };
        for command in commands.drain() {
            run_from_ui(command, &mut ctx);
        }
        // Once the widgets' commands ran: a control moved this frame acts on the values they
        // left.
        for command in commands_from_controls(&mut ctx) {
            run_from_ui(command, &mut ctx);
        }
        for (command, reply) in requests.drain(..) {
            reply.send(execute_and_publish(
                command,
                None,
                "test",
                &mut ctx,
                server,
                command_log,
            ));
        }
        if let Some(server) = server {
            answer_server_requests(server, &mut ctx, command_log);
        }
        // Against the editor as the frame's commands left it.
        if commands.judge_shown(&ctx) {
            ctx.ui.ctx().request_repaint();
        }
        window_captures.append(&mut ctx.take_window_captures());
        ui_automation.asked(ctx.take_ui_tree_requests());
        preview_captures.queue(ctx.take_capture_requests());
        if ctx.recompile_requested {
            *last_compiled = None;
        }
        // Taken while `ctx` still borrows the GPU lane. A restart keeps the
        // value store: they fire in the restarted simulation.
        let events_to_trigger = take(&mut ctx.events_to_trigger);
        if ctx.restart_requested {
            self.gpu_lane.restart_preview();
        }
        for key in events_to_trigger {
            if let Err(error) = self.gpu_lane.trigger_event(key) {
                self.errors.report(error, None);
            }
        }
    }

    /// Once the frame has run.
    #[tracing::instrument(skip_all)]
    pub fn after_frame(&mut self) {
        let timer = self.frame_times.begin_phase(Phase::AfterFrame);
        self.apply_debug_option_changes();
        self.answer_ui_tree_requests();
        // Start deriving the scenes and reflecting the rules this frame edited: its commands, and
        // the hot reloads and merges its Main slices applied. Once a frame, as for saving: the
        // document has no tasks to start them itself, and the preview's compile waits for them
        // anyway, through the scene's pending interface.
        self.land_wanted();
        if let Err(error) = self.projects.save_soon(&self.document) {
            self.errors.report(error, None);
        }
        self.frame_times.end_phase(timer);
    }

    /// A task that failed with nobody to read its output: the error would
    /// reach no one otherwise.
    fn surface_unread_task_failures(&mut self) {
        for task in self.tasks.take_unread_failures() {
            let error = task
                .error
                .unwrap_or_else(|| internal_error!("the task failed without saying why"));
            self.errors
                .report(error.context(format!("'{}' failed", task.name)), None);
        }
    }

    /// A command the UI issued answers later through a task; a failure is
    /// shown where every other command's is.
    fn surface_failed_ui_answers(&mut self) {
        let mut failed = Vec::new();
        self.ui_answers.retain(|handle| match handle.try_end() {
            None => true,
            Some(TaskEnd::Done(_) | TaskEnd::Cancelled) => false,
            Some(TaskEnd::Failed(error)) => {
                failed.push(error);
                false
            }
        });
        for error in failed {
            self.errors.report(error, None);
        }
    }

    /// Saves the debug options when one changed, and applies what one does
    /// outside the code that reads it.
    fn apply_debug_option_changes(&mut self) {
        let options_on = debug_options::options_on();
        if options_on == self.saved_debug_options {
            return;
        }
        debug_options::apply_effects();
        // Recorded even when saving fails, so the error is logged once
        // rather than every frame.
        self.saved_debug_options = options_on;
        #[cfg(not(target_arch = "wasm32"))]
        // Refused only while shutting down, when nothing is left to save for.
        if let Err(error) = self.debug_options_saver.arm() {
            self.errors.report(
                error.internal_context("the debug options could not be scheduled for saving"),
                None,
            );
        }
    }
}

/// What the preview's spinner shows, given how long a compile and a load have
/// lasted. Their end wakes a frame itself (the tasks' wake hook); the spinner
/// is owed one once either has lasted long enough to show it.
fn spinner(
    ctx: &Context,
    compiling_for: Option<Duration>,
    loading_for: Option<Duration>,
) -> Option<Busy> {
    for remaining in [compiling_for, loading_for]
        .into_iter()
        .flatten()
        .filter_map(|age| SPINNER_DELAY.checked_sub(age))
    {
        ctx.request_repaint_after(remaining);
    }
    if compiling_for.is_some_and(|age| age >= SPINNER_DELAY) {
        Some(Busy::Compiling)
    } else if loading_for.is_some_and(|age| age >= SPINNER_DELAY) {
        Some(Busy::Loading)
    } else {
        None
    }
}

/// About, the two ways to write to us, the log they send, and the
/// performance report a bug report can carry.
fn show_help_menu(
    ui: &mut Ui,
    commands: &mut CommandQueue,
    performance_recording: Option<&PerformanceRecording>,
    now: web_time::Instant,
) {
    command_button::<commands::help::About>(ui, commands, Button::new("About Coollab"));
    ui.separator();
    if ui.button("Report a bug...").clicked() {
        commands.push(open_feedback(FeedbackKind::Bug));
    }
    if ui.button("Send feedback...").clicked() {
        commands.push(open_feedback(FeedbackKind::Feedback));
    }
    command_button::<commands::log::Reveal>(ui, commands, Button::new("Show the log file"));
    ui.separator();
    match performance_recording {
        None => {
            command_button::<commands::profiler::StartPerformanceReport>(
                ui,
                commands,
                Button::new("Record a performance report..."),
            )
            .on_hover_text(format!(
                "Records what Coollab does while you reproduce what is slow, for {} seconds at most, then opens a bug report to send it with.",
                LONGEST_RECORDING.as_secs()
            ));
        }
        Some(recording) => {
            command_button::<commands::profiler::StopPerformanceReport>(
                ui,
                commands,
                Button::new(format!(
                    "Stop the performance report ({} s left)",
                    recording.seconds_left(now)
                )),
            );
        }
    }
}

/// The feedback dialog, blank, on the `kind` tab.
fn open_feedback(kind: FeedbackKind) -> commands::feedback::Open {
    commands::feedback::Open {
        draft: Draft {
            kind,
            ..Draft::default()
        },
    }
}

fn show_file_menu(
    ui: &mut Ui,
    commands: &mut CommandQueue,
    projects: &Projects,
    settings: &Settings,
) {
    command_button::<commands::project::New>(ui, commands, Button::new("New project"));
    command_button::<commands::project::OpenDialog>(ui, commands, Button::new("Open project..."));
    let current = projects.current.as_ref().map(Project::folder);
    let recent: Vec<&PathBuf> = settings
        .recent_projects
        .iter()
        .filter(|folder| Some(folder.as_path()) != current)
        .collect();
    ui.menu_button("Open recent", |ui| {
        if recent.is_empty() {
            ui.weak("No other project yet");
        }
        for folder in recent {
            if ui.button(display_filename(folder)).clicked() {
                commands.push(commands::project::Open {
                    path: folder.clone(),
                });
            }
        }
    });
    command_button::<commands::project::SaveAsDialog>(
        ui,
        commands,
        Button::new("Save project as..."),
    );
    ui.separator();
    command_button::<commands::project::ImportDialog>(ui, commands, Button::new("Import files..."));
    command_button::<commands::project::ImportFolderDialog>(
        ui,
        commands,
        Button::new("Import a folder..."),
    );
    command_button::<commands::project::CleanupDialog>(
        ui,
        commands,
        Button::new("Clean up the project..."),
    );
    command_button::<commands::scene::ImportDialog>(ui, commands, Button::new("Import scene..."));
    command_button::<commands::scene::ExportDialog>(ui, commands, Button::new("Export scene..."));
    command_button::<commands::image_export_dialog::Open>(
        ui,
        commands,
        Button::new("Export image..."),
    );
}

impl EditorState {
    /// Keeps a performance report to send, and opens the bug report that
    /// sends it: a draft already open keeps what the user wrote.
    pub fn offer_performance_bundle(&mut self, bundle: Arc<PerformanceBundle>) {
        self.feedback.performance_bundle = Some(bundle);
        let dialog = &mut self.feedback.dialog;
        let mut draft = if dialog.open {
            take(&mut dialog.draft)
        } else {
            Draft::default()
        };
        draft.kind = FeedbackKind::Bug;
        draft.attach_performance = true;
        dialog.open(draft);
    }
}

impl EditorState {
    /// The slow-preview status (`slow_preview.rs`): set as the preview turns
    /// slow, naming its costliest UiNode, and cleared as it turns fast again.
    /// Its text stays as it was set, so it is logged once.
    fn update_slow_preview_status(&mut self) {
        // TODO(Profiling) Never in Perform mode, once it exists: nothing may distract during a show.
        let now = Instant::now();
        let frames_per_second = self.frame_times.frames_per_second();
        let change = self.slow_preview.observe(PreviewFrame {
            now,
            frames_per_second,
            preview_time: self.preview_profile.last_counted_frame_time(),
            is_animating: self.preview_profile.is_animating(now),
            compiled_at: self.preview_compiled_at,
        });
        match change {
            SlowPreviewChange::BecameSlow => {
                let (error, location) = self.slow_preview_error(frames_per_second);
                self.errors
                    .set_status(StatusKey::SlowPreview, error, location);
            }
            SlowPreviewChange::BecameFast => self.errors.clear_status(&StatusKey::SlowPreview),
            SlowPreviewChange::Unchanged => {}
        }
    }

    /// What the slow-preview status says, and the UiNodes it points at.
    fn slow_preview_error(&self, frames_per_second: f64) -> (Error, Option<Location>) {
        let fix = "turn on Performance, above the graph: each node shows what it costs";
        let costliest = self.preview_profile.costliest_nodes(&self.document);
        if costliest.is_empty() {
            return (
                user_error!("the preview runs at {frames_per_second:.0} fps").fix(fix),
                None,
            );
        }
        let costs: Vec<String> = costliest
            .iter()
            .map(|(_, name, timing)| {
                format!("'{name}' takes {:.0} ms", timing.median_in_milliseconds)
            })
            .collect();
        (
            user_error!(
                "the preview runs at {frames_per_second:.0} fps: {}",
                costs.join(", ")
            )
            .fix(fix),
            // TODO(Profiling) a placement nested in a UiNode, or held in a wire into it, is timed
            // apart from the UiNode, whose badge shows the UiNode's own cost alone: that badge to
            // add them up.
            Some(Location::CostliestNodes(
                (costliest.into_iter()).map(|(node, _, _)| node).collect(),
            )),
        )
    }
}

/// One refresh of the display the window is on.
pub(super) struct FrameBudget {
    pub per_frame: Duration,
    /// When the display was last asked. `None` before it ever was.
    measured_at: Option<Instant>,
}

impl FrameBudget {
    /// Until a display says otherwise: 60 Hz.
    const DEFAULT_REFRESH_RATE_IN_MILLIHERTZ: u32 = 60_000;

    fn new(refresh_rate_in_millihertz: u32, measured_at: Option<Instant>) -> Self {
        Self {
            per_frame: Duration::from_secs_f64(1000.0 / f64::from(refresh_rate_in_millihertz)),
            measured_at,
        }
    }
}

impl Default for FrameBudget {
    fn default() -> Self {
        Self::new(Self::DEFAULT_REFRESH_RATE_IN_MILLIHERTZ, None)
    }
}

impl EditorState {
    /// Asks the display its refresh rate at most once a second, and only
    /// while the badges show: a query of the OS each time.
    fn refresh_frame_budget(&mut self) {
        const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
        if !self.settings.show_performance()
            || self
                .frame_budget
                .measured_at
                .is_some_and(|measured_at| measured_at.elapsed() < REFRESH_INTERVAL)
        {
            return;
        }
        let refresh_rate_in_millihertz = self
            .window
            .as_deref()
            .and_then(winit::window::Window::current_monitor)
            .and_then(|monitor| monitor.refresh_rate_millihertz())
            .filter(|millihertz| *millihertz > 0)
            .unwrap_or(FrameBudget::DEFAULT_REFRESH_RATE_IN_MILLIHERTZ);
        self.frame_budget = FrameBudget::new(refresh_rate_in_millihertz, Some(Instant::now()));
    }
}
