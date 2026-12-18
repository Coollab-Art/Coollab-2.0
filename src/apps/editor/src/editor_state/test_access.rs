use super::EditorState;
use crate::command::{Answer, Command, History, Palette, Reply};
use crate::document::{Document, Edit, NodeId};
use crate::image_export_dialog::ImageExportDialog;
use crate::node_graph::NodeGraphState;
use crate::performance_report::PerformanceBundle;
use crate::quit::Quit;
use coollab_scenes::SceneLibrary;
use runtime::Simulation;
use slots::SlotId;
use slots::prelude::Value;

/// What `test_harness` reads and does, which the editor itself never needs.
#[cfg(any(test, feature = "test-support"))]
impl EditorState {
    /// Runs `command` with the next frame's commands. The answer arrives once
    /// that frame has run.
    pub fn request(&mut self, command: Box<dyn Command>) -> Answer {
        let (reply, answer) = Reply::new();
        self.requests.push((command, reply));
        answer
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    /// The value the preview's simulation reads `node`'s unwired `slot`
    /// through, as its last step read it. `None` while that input is not
    /// compiled.
    pub fn slot_value_read(&self, node: NodeId, slot: &str) -> Option<Value> {
        let key = (self.document).unwired_input_key(node, &SlotId::new(slot).ok()?)?;
        let simulation = self.gpu_lane.preview.simulation()?;
        simulation.values().value(&key).cloned()
    }

    /// The run each state of the preview's simulation is in
    /// (`Simulation::state_runs`): what tells whether an edit seeded them
    /// again. Empty while nothing is compiled.
    pub fn state_runs(&self) -> Vec<runtime::Key> {
        self.gpu_lane
            .preview
            .simulation()
            .map(Simulation::state_runs)
            .unwrap_or_default()
    }

    /// The scene key of what the preview last started compiling
    /// (`EditorState::compile_key`): what a change recompiling it moves.
    pub fn last_compiled_scene_key(&self) -> Option<u64> {
        self.last_compiled.as_ref().and_then(|key| key.scene_key)
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn node_graph(&self) -> &NodeGraphState {
        &self.node_graph
    }

    pub fn thumbnails(&self) -> &super::Thumbnails {
        &self.thumbnails
    }

    /// Shows the scene of `node` and renders `node` in place of its output,
    /// or the output again for `None` ([`NodeGraphState::render_in_tests`]).
    #[cfg(test)]
    pub fn render_in_tests(&mut self, node: Option<NodeId>) {
        if let Some(scene) = node.and_then(|node| self.document.scene_of(node)) {
            self.node_graph.show_scene(scene);
        }
        self.node_graph.render_in_tests(node);
    }

    pub fn tasks(&self) -> &tasks::Tasks {
        &self.tasks
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn image_export_dialog(&self) -> &ImageExportDialog {
        &self.image_export_dialog
    }

    pub fn quit(&self) -> &Quit {
        &self.quit
    }

    pub fn feedback_dialog(&self) -> &crate::feedback::FeedbackDialog {
        &self.feedback.dialog
    }

    /// The last performance report recorded.
    pub fn performance_bundle(&self) -> Option<&PerformanceBundle> {
        self.feedback.performance_bundle.as_deref()
    }

    pub fn scene_library(&self) -> &SceneLibrary {
        &self.scene_library
    }

    /// For a test that edits a UiNode's file, as the watcher would.
    pub fn scene_library_mut(&mut self) -> &mut SceneLibrary {
        &mut self.scene_library
    }

    /// For an edit no command makes yet, applied off the undo history.
    pub fn apply_unrecorded(&mut self, edits: Vec<Edit>) -> utils::Result<()> {
        self.document.apply_unrecorded(edits)
    }

    /// Whether a compile is in flight, a command's work is still waiting on
    /// a frame, a job the UI started (an export) is still running, or a check
    /// or a save is still on its way to the disk - what is owed and not yet a
    /// running task. The test harness waits for every task besides. A new job
    /// that only starts a frame later belongs here, or `TestEditor::settle`
    /// returns in the gap and a test reads before it ran.
    pub fn is_busy(&self) -> bool {
        self.compiling.is_some()
            || self.widget_renders.is_compiling()
            // A job's result shows only on the next frame: not idle while
            // loading.
            || self.preview_loading_since.is_some()
            || self.wants_accesskit()
            || !self.window_captures.is_empty()
            || !self.ui_answers.is_empty()
            || self.image_export_dialog.is_checking()
            || self.image_export_dialog.is_exporting()
            || self.debug_options_saver.is_armed()
            || self.settings.is_saving()
            || self.projects.current.is_none()
            || self.projects.saver.is_armed()
            || self.projects.is_saving_view()
            // The files an edit left to copy in, spawned next frame.
            || (self.projects.current.is_some()
                && self.bring_ins_looked_for_at != Some(self.document.revision()))
    }

    pub fn preview_profile(&self) -> &crate::preview_profile::PreviewProfile {
        &self.preview_profile
    }

    pub fn runtime(&self) -> &runtime::Runtime {
        &self.gpu_lane.runtime
    }

    pub fn preview_clock(&self) -> &runtime::LiveClock {
        &self.gpu_lane.clock
    }

    /// The devices, through which a test plays a MIDI controller (`Devices::push_event`).
    pub fn controller_devices(&self) -> &control::Devices {
        self.controllers.devices()
    }

    /// The clock the preview's simulation last stepped on; `None` while nothing is compiled, or
    /// before its first step.
    pub fn preview_stepped_on(&self) -> Option<runtime::Clock> {
        self.gpu_lane
            .preview
            .simulation()
            .and_then(Simulation::stepped_on)
    }

    /// Moves the preview's clock to frame 0 at `time_in_nanoseconds`, playing or paused as it
    /// was: its next frame is that one.
    pub fn set_preview_time(&mut self, time_in_nanoseconds: i64) {
        let clock = &self.gpu_lane.clock;
        self.gpu_lane.clock = runtime::LiveClock::starting_at(
            time_in_nanoseconds,
            clock.is_playing(),
            clock.current().frame_rate_in_hertz,
        );
    }

    /// The audio role's argument the preview's last step heard.
    pub fn preview_audio_argument(&self) -> Vec<runtime::Data> {
        self.gpu_lane.preview_audio.last_argument()
    }

    /// The size the preview renders at: `None` while the Preview tab is not laid out.
    pub fn preview_size(&self) -> Option<utils::ImageSize> {
        self.preview_size
    }

    /// What the preview's simulation outputs, advanced to the frame's clock and rendered as the
    /// preview renders it: one `Data` per part of its output, a Table's columns each. `None`
    /// while nothing is compiled or the Preview tab is not laid out.
    pub fn render_preview_outputs(&mut self) -> Option<utils::Result<Vec<runtime::Data>>> {
        let render_size = self.preview_size?;
        let clock = self.gpu_lane.clock.current();
        let preview_roles = self.preview_roles(render_size, clock);
        let super::GpuLane {
            runtime: executor,
            preview,
            ..
        } = &mut self.gpu_lane;
        let roles = |clock| preview_roles.on(clock);
        let rendered = preview.advance_and_render(executor, clock, roles, None)?;
        Some(rendered.map(runtime::LiveEvaluation::into_value))
    }

    /// The pixel in the middle of the image the preview renders, as [`Self::render_preview_outputs`]
    /// renders it, read back as 8-bit RGBA. `None` as there.
    #[expect(
        clippy::disallowed_methods,
        reason = "a test waits for the pixel it asserts on, on no UI a user watches"
    )]
    pub fn render_preview_middle_pixel(&mut self) -> Option<utils::Result<[u8; 4]>> {
        let outputs = match self.render_preview_outputs()? {
            Ok(outputs) => outputs,
            Err(error) => return Some(Err(error)),
        };
        let [runtime::Data::Image(image)] = &outputs[..] else {
            return Some(Err(utils::internal_error!(
                "the preview outputs no single image"
            )));
        };
        let pixels = match self.gpu_lane.runtime.to_cpu_image_rgba8(image) {
            Ok(pixels) => pixels,
            Err(error) => return Some(Err(error)),
        };
        Some(Ok(pixels
            .get_pixel(pixels.width() / 2, pixels.height() / 2)
            .0))
    }

    /// The preview compiles that ended this session, cancelled ones
    /// included.
    pub fn compiles_ended(&self) -> u64 {
        self.tasks
            .statistics()
            .iter()
            .find(|of_kind| of_kind.kind == utils::short_type_name::<super::graph::GraphCompile>())
            .map_or(0, |of_kind| of_kind.count)
    }

    /// How many of the Inspector's widgets show their render (`widget_renders`).
    pub fn widget_renders_shown(&self) -> usize {
        self.widget_renders.shown_count()
    }

    /// Why each of the Inspector's widgets failing to show its render shows none.
    pub fn widget_render_failures(&self) -> Vec<utils::Error> {
        self.widget_renders.failures()
    }

    pub fn projects(&self) -> &crate::project::Projects {
        &self.projects
    }

    /// The notices the toasts show, oldest first.
    pub fn notices(&self) -> Vec<&str> {
        self.toasts.notices()
    }

    /// What the last check of the project's files found.
    pub fn origins(&self) -> &crate::project::Origins {
        &self.origins
    }

    /// The import waiting for the user to say what to do with its big files.
    pub fn large_import(&self) -> Option<&crate::import_prompt::LargeImport> {
        self.large_import.as_ref()
    }
}
