//! The whole editor, UI included, run headless in an `egui_kittest` harness:
//! what an editor test drives with commands, clicks and keys, and asserts on
//! through the document, the history and the AccessKit tree.
//!
//! Every test editor starts from scratch: its own empty user data folder, no
//! HTTP server, a fixed scene library. And every test fails on an error the
//! editor surfaced that it did not take with `take_error`. Why it is shaped
//! this way: `194-Editor UI Tests.md`.

use crate::command::commands::graph::{Paste, PortableNodes};
use crate::command::registry::{self, CommandCall};
use crate::command::{Answer, Command, CommandCompletion, CommandOutput};
use crate::document::test_support::library;
use crate::document::{NodeId, ProjectedNode, SceneId};
use crate::editor_state::{EditorEnvironment, EditorState, PaintTarget};
use crate::errors::Errors;
use crate::frame_times::WindowPresence;
use crate::inspector::INSPECTOR_LABEL;
use crate::logging::LibraryEvents;
use crate::logging::test_support::LogCapture;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, Node};
use egui_noodle::Graph;
use runtime::{OperationKind, Runtime, new_instance, request_gpu};
use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tasks::{Family, TaskEnd};
use tempfile::TempDir;
use utils::lock;
use utils::{Error, Result, UiThreadScope, user_error};

/// Debug options are process-wide (`185-Debug Options.md`), so two editors
/// running at once would switch each other's. One test editor at a time.
static ONE_EDITOR_AT_A_TIME: Mutex<()> = Mutex::new(());

/// One GPU device for every test editor: requesting one costs about a
/// second. Each editor still gets its own `Runtime`, so no GPU state is
/// shared but the device's.
static GPU: OnceLock<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> = OnceLock::new();

/// The GPU every test editor runs on, requested on first use.
pub fn shared_gpu() -> &'static (wgpu::Adapter, wgpu::Device, wgpu::Queue) {
    GPU.get_or_init(|| pollster::block_on(request_gpu(&new_instance(), None)).unwrap())
}

/// How long a test waits for the editor to settle - a compile on a worker,
/// a command answered after a later frame - before it fails.
const PATIENCE: Duration = Duration::from_secs(20);

/// How many frames in a row an animating preview has nothing else in flight
/// before it is settled (`TestEditor::settle`): egui asks for every frame,
/// so these are what a window that just opened gets to find its size.
const IDLE_FRAMES_OF_AN_ANIMATION: usize = 4;

pub struct TestEditor {
    harness: Harness<'static, Option<EditorState>>,
    /// The texture changes of the frames since the last paint, which the
    /// editor's renderer needs to paint the next.
    textures_delta: Arc<Mutex<egui::TexturesDelta>>,
    /// `None` only while `restart` hands it on.
    user_data: Option<TempDir>,
    /// What the editor surfaced that no test claimed yet.
    surfaced_errors: Vec<Error>,
    /// What tells an error the test expects whenever it comes: taken as it
    /// surfaces ([`Self::expect_errors_carrying`]).
    expected: Vec<fn(&Error) -> bool>,
    /// How far [`Self::advance`] moved the task system's clock past the
    /// system's.
    clock_offset: Arc<Mutex<Duration>>,
    /// Whether a cursor the editor moves reports its move as a pointer event,
    /// as the OS usually does - Windows not always.
    pub reports_cursor_moves: bool,
    _one_at_a_time: MutexGuard<'static, ()>,
    /// What the editor logged, printed when the test fails. Last, so it
    /// still captures the editor closing.
    log: LogCapture,
}

impl TestEditor {
    #[expect(
        clippy::new_without_default,
        reason = "it starts a whole editor: no default value"
    )]
    pub fn new() -> Self {
        Self::with_user_data(tempfile::tempdir().unwrap())
    }

    /// An editor starting on the folders `prepare` filled: files an older version left there.
    pub fn starting_with(prepare: impl FnOnce(&crate::directories::Directories)) -> Self {
        let user_data = tempfile::tempdir().unwrap();
        prepare(&crate::directories::Directories::in_folder(
            user_data.path(),
        ));
        Self::with_user_data(user_data)
    }

    fn with_user_data(user_data: TempDir) -> Self {
        // A test that failed while holding it leaves nothing behind that the
        // next one depends on: every editor resets the debug options.
        let one_at_a_time = lock(&ONE_EDITOR_AT_A_TIME);
        let log = LogCapture::start();
        let textures_delta = Arc::new(Mutex::new(egui::TexturesDelta::default()));
        let mut harness = Harness::builder()
            .renderer(DeltaCollector(textures_delta.clone()))
            .with_size(egui::vec2(1280.0, 720.0))
            // Real frames are this far apart, and double clicks and the
            // history's idle timeout are measured in frames' time.
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, editor: &mut Option<EditorState>| {
                    if let Some(editor) = editor {
                        // The test thread stands for the window's, while a frame runs.
                        let _ui_thread = UiThreadScope::enter();
                        // A test stands for a user watching its every frame.
                        editor.before_frame(WindowPresence::Frontmost);
                        editor.ui(ui);
                        editor.after_frame();
                    }
                },
                None,
            );
        let clock_offset = Arc::new(Mutex::new(Duration::ZERO));
        let environment = EditorEnvironment {
            directories: crate::directories::Directories::in_folder(user_data.path()),
            log: None,
            errors: Errors::default(),
            feedback_endpoint: None,
            library_events: LibraryEvents::default(),
            scope_recorder: log.scope_recorder.clone(),
            scene_library: library(),
            load_library_files: false,
            server_port: None,
            window: None,
            watch_for_freezes: false,
            build_blitters_ahead: false,
            open_devices: control::OpenDevices::No,
            clock: Some({
                let clock_offset = clock_offset.clone();
                Arc::new(move || Instant::now() + *lock(&clock_offset))
            }),
        };
        let (adapter, device, queue) = shared_gpu().clone();
        let editor = EditorState::new(
            &harness.ctx,
            Runtime::new_from_existing(adapter, device, queue),
            wgpu::TextureFormat::Rgba8Unorm,
            environment,
        )
        .unwrap();
        *harness.state_mut() = Some(editor);
        // The editor's theme brought its animations back.
        harness
            .ctx
            .all_styles_mut(|style| style.animation_time = 0.0);

        let mut test_editor = Self {
            harness,
            textures_delta,
            user_data: Some(user_data),
            surfaced_errors: Vec::new(),
            expected: Vec::new(),
            clock_offset,
            reports_cursor_moves: true,
            _one_at_a_time: one_at_a_time,
            log,
        };
        test_editor.settle();
        test_editor
    }

    /// Quits the editor and opens a new one on the same user data folder, as
    /// a user quitting and relaunching would.
    pub fn restart(mut self) -> Self {
        self.run_command(crate::command::commands::process::Quit)
            .unwrap();
        self.step_until("the editor may exit", |editor| editor.may_exit());
        let user_data = self.user_data.take().unwrap();
        let expected = std::mem::take(&mut self.expected);
        drop(self);
        let mut restarted = Self::with_user_data(user_data);
        restarted.expected = expected;
        restarted
    }

    /// Moves the task system's clock on by `by`, as if that much time had
    /// passed: what wakes a task sleeping that long. Wall-clock times written
    /// in files - heartbeats - do not move.
    pub fn advance(&mut self, by: Duration) {
        *lock(&self.clock_offset) += by;
        self.tasks().clock_moved();
    }

    /// For kittest's queries (`get_by_label`, `get_by_role`, ...) and input
    /// (`key_press`, `drag_at`, ...). Input lands on the next `step`.
    pub fn ui(&self) -> &Harness<'static, Option<EditorState>> {
        &self.harness
    }

    /// The number widgets the Inspector shows, in order; none while its tab is closed.
    pub fn inspector_number_widgets(&self) -> Vec<egui_kittest::Node<'_>> {
        use egui::accesskit::Role;
        (self.harness)
            .query_by_role_and_label(Role::Group, INSPECTOR_LABEL)
            .into_iter()
            .flat_map(|inspector| {
                inspector
                    .query_all_by_role(Role::SpinButton)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Types `text` into the empty text field showing `placeholder`,
    /// focusing it first, and fails unless the field then holds `text`: input
    /// no widget has the focus for is dropped silently.
    pub fn type_into(&mut self, placeholder: &str, text: &str) {
        self.focus_text_field(placeholder);
        self.focused_text_field().type_text(text);
        self.settle();
        let typed = self.focused_text_field().value().unwrap_or_default();
        assert_eq!(
            typed, text,
            "the field \"{placeholder}\" missed some of the text"
        );
    }

    /// Gives the keyboard to the empty text field showing `placeholder` (egui
    /// gives a field its placeholder only while it is empty).
    pub fn focus_text_field(&mut self, placeholder: &str) {
        self.harness
            .get_by(|node| is_text_field(node) && node.placeholder() == Some(placeholder))
            .focus();
        self.settle();
    }

    /// The text field with the focus. Panics when none has it.
    pub fn focused_text_field(&self) -> Node<'_> {
        self.harness
            .get_by(|node| is_text_field(node) && node.is_focused())
    }

    /// One frame, or one per input event queued since the last.
    pub fn step(&mut self) {
        // A `window.click` the editor resolved, landing as a host's input
        // does.
        let clicks = self
            .harness
            .state_mut()
            .as_mut()
            .unwrap()
            .take_input_events();
        for click in clicks {
            self.harness.event(click);
        }
        self.harness.step();
        self.paint();
        self.note_surfaced_error();
        self.move_the_cursor_as_asked();
    }

    /// Moves the pointer where the frame asked the window to move the cursor
    /// (`ViewportCommand::CursorPosition`, a number's drag), as the OS
    /// reports such a move: a pointer event before any input the test sends
    /// next.
    fn move_the_cursor_as_asked(&mut self) {
        if !self.reports_cursor_moves {
            return;
        }
        let moved_to = (self
            .harness
            .output()
            .viewport_output
            .get(&egui::ViewportId::ROOT))
        .and_then(|viewport| {
            (viewport.commands.iter())
                .rev()
                .find_map(|command| match command {
                    egui::ViewportCommand::CursorPosition(at) => Some(*at),
                    _ => None,
                })
        });
        if let Some(at) = moved_to {
            self.harness.event(egui::Event::PointerMoved(at));
        }
    }

    /// Paints the frame as a host does, without a surface: what answers a
    /// `window.screenshot`.
    fn paint(&mut self) {
        let textures_delta = std::mem::take(&mut *lock(&self.textures_delta));
        let output = self.harness.output();
        let shapes = output.shapes.clone();
        let pixels_per_point = output.pixels_per_point;
        let size = self.harness.ctx.content_rect().size() * pixels_per_point;
        let ctx = self.harness.ctx.clone();
        let editor = self.harness.state_mut().as_mut().unwrap();
        editor.paint(
            &ctx,
            shapes,
            textures_delta,
            pixels_per_point,
            PaintTarget {
                surface_texture: None,
                size_in_pixels: [size.x as u32, size.y as u32],
            },
        );
        // The window's present, which waits for the GPU, is what keeps the
        // app from submitting faster than the GPU renders; with no surface,
        // nothing else would. A software GPU (WARP, lavapipe) then falls
        // further behind each step, and since the device is shared, the next
        // test's readbacks queue behind this one's frames.
        (shared_gpu().1)
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the GPU finishes the frame");
    }

    /// Frames until the editor has nothing left in flight - the preview
    /// compiled, every command answered - and egui asks for no more: a
    /// window that just opened takes a few frames to find its size. A
    /// `Family::Background` task is not waited for: a test that needs one
    /// steps until what it does is seen.
    ///
    /// A preview that animates never stops: it asks for every next frame,
    /// and its readbacks - a particle pool's, one started as the last lands -
    /// are never all done. Neither is waited for while it animates: it is
    /// settled once nothing else is in flight for `IDLE_FRAMES_OF_AN_ANIMATION`
    /// frames. What a readback gives may land after: a test asserting it
    /// steps until it sees it.
    pub fn settle(&mut self) {
        let mut idle_frames = 0;
        self.step_until("the editor settled", |editor| {
            let animating = editor.preview_profile().is_animating(Instant::now());
            let idle = !editor.is_busy() && !editor.has_unfinished_tasks(animating);
            idle_frames = if idle { idle_frames + 1 } else { 0 };
            idle && (!editor.wants_another_frame()
                || (animating && idle_frames >= IDLE_FRAMES_OF_AN_ANIMATION))
        });
    }

    /// Whether a task something waits on is still live: any but a
    /// `Family::Background` one - a poll that never ends, an autosave, a
    /// dummy task a test started - and but a readback when `but_readbacks`.
    /// What the editor started by itself - copying a project's files in - is
    /// waited for with the rest, without `is_busy` having to name it.
    fn has_unfinished_tasks(&self, but_readbacks: bool) -> bool {
        let read_back: &str = OperationKind::ReadBack.into();
        self.tasks().live_snapshot().iter().any(|task| {
            task.effective_family != Family::Background
                && !(but_readbacks && task.kind == read_back)
        })
    }

    /// Steps until `done` holds, failing the test after `PATIENCE`.
    pub(crate) fn step_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let started = Instant::now();
        loop {
            self.step();
            if done(self) {
                return;
            }
            assert!(
                started.elapsed() < PATIENCE,
                "{what}: not in {PATIENCE:?} - live tasks: {:#?}",
                self.tasks().live_snapshot()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Whether egui asked for a frame right away: an idle editor never does.
    pub fn wants_another_frame(&self) -> bool {
        self.harness
            .output()
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|viewport| viewport.repaint_delay.is_zero())
    }

    /// Queues `command` for the next frame's commands, without stepping: for
    /// a test counting the frames until it shows. Its answer arrives once
    /// that frame ran.
    pub fn queue_command(&mut self, command: impl Command + 'static) -> Answer {
        self.harness
            .state_mut()
            .as_mut()
            .unwrap()
            .request(Box::new(command))
    }

    /// A blank graph scene of its own beside the project's first, shown
    /// and drawn once, so the canvas shows it where a test points
    /// ([`EditorState::add_blank_graph_scene`]).
    #[cfg(test)]
    pub fn add_blank_graph_scene(&mut self) -> SceneId {
        let scene = (**self).add_blank_graph_scene();
        self.settle();
        scene
    }

    /// The graph of the scene the canvas shows: what a test places its
    /// UiNodes in.
    pub fn shown_graph(&self) -> &Graph<ProjectedNode, NodeId> {
        let scene = self.shown_scene();
        self.document()
            .scene_graph(scene)
            .expect("the shown scene is a graph")
    }

    /// The scene the Nodes tab shows.
    pub fn shown_scene(&self) -> SceneId {
        self.node_graph()
            .shown_scene(self.document())
            .expect("the project has a scene")
    }

    /// Where `node`'s header is on screen, as the canvas last drew it: what
    /// grabs it to drag it.
    pub fn header_on_screen(&self, node: NodeId) -> egui::Pos2 {
        let layout = self.node_graph().canvas.layout();
        layout.to_global * layout.nodes[&node].grab_point()
    }

    /// Pastes a copy of `nodes` into the shown scene, its top-left corner at
    /// `at`.
    pub fn paste_copy_of(&mut self, nodes: BTreeSet<NodeId>, at: egui::Pos2) {
        let text = self.portable_text(nodes);
        let scene = self.shown_scene();
        self.run_command(Paste { scene, at, text }).unwrap();
    }

    /// Presses the primary button at `pos`, a frame to move there and one
    /// to press.
    pub fn press(&mut self, pos: egui::Pos2) {
        self.harness.event(egui::Event::PointerMoved(pos));
        self.step();
        self.harness.event(primary_button(pos, true));
        self.step();
    }

    /// Releases the primary button at `pos`, and settles.
    pub fn release(&mut self, pos: egui::Pos2) {
        self.harness.event(primary_button(pos, false));
        self.settle();
    }

    /// Drags with the primary button from `from` to `to`, and settles.
    pub fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) {
        self.drag_through(from, &[to]);
    }

    /// Presses at `press`, moves the pointer to each of `stops` in turn, a few frames to each,
    /// releases at the last, and settles.
    pub fn drag_through(&mut self, press: egui::Pos2, stops: &[egui::Pos2]) {
        const MOVES_PER_STOP: usize = 4;
        let mut positions = Vec::new();
        let mut from = press;
        for &to in stops {
            positions.extend(
                (1..=MOVES_PER_STOP).map(|step| from.lerp(to, step as f32 / MOVES_PER_STOP as f32)),
            );
            from = to;
        }
        self.drag_frame_by_frame(press, &positions, from);
    }

    /// Presses at `press`, moves the pointer to each of `positions`, and releases at `release`,
    /// then settles: the viewport commands each frame sent, in order. Each event is a frame of its
    /// own, as egui needs to see a drag start and a drag-and-drop payload reach the widget it is
    /// released over; none is settled, since a drag still held never settles.
    pub fn drag_frame_by_frame(
        &mut self,
        press: egui::Pos2,
        positions: &[egui::Pos2],
        release: egui::Pos2,
    ) -> Vec<egui::ViewportCommand> {
        let mut events = vec![
            egui::Event::PointerMoved(press),
            primary_button(press, true),
        ];
        events.extend(positions.iter().map(|&at| egui::Event::PointerMoved(at)));
        events.push(primary_button(release, false));
        let commands = self.frame_per_event(events);
        self.settle();
        commands
    }

    /// A frame per event: the viewport commands each frame sent, in order. No settling: a drag
    /// still held never settles.
    pub fn frame_per_event(&mut self, events: Vec<egui::Event>) -> Vec<egui::ViewportCommand> {
        let mut commands = Vec::new();
        for event in events {
            self.harness.event(event);
            self.step();
            if let Some(viewport) =
                (self.harness.output().viewport_output).get(&egui::ViewportId::ROOT)
            {
                commands.extend(viewport.commands.iter().cloned());
            }
        }
        commands
    }

    /// `nodes` as `graph.copy` puts them on the clipboard.
    pub fn portable_text(&mut self, nodes: BTreeSet<NodeId>) -> String {
        let answer = self.run_command_json(PortableNodes { nodes });
        answer
            .as_str()
            .unwrap_or_else(|| panic!("expected the nodes as text, got {answer}"))
            .to_owned()
    }

    /// Runs one command as a client would, and waits for its answer, a
    /// pending one included. Panics, with its reason, when the command is
    /// unavailable: a test whose command silently does nothing would pass. A
    /// test meaning to check a refusal calls [`Self::try_run_command`].
    pub fn run_command(&mut self, command: impl Command + 'static) -> Result<CommandOutput> {
        self.run_boxed_command(Box::new(command))
    }

    /// Runs `command` and returns its JSON answer; panics on any other.
    pub fn run_command_json(&mut self, command: impl Command + 'static) -> serde_json::Value {
        json_answer(self.run_command(command))
    }

    /// The same, with the command spelled as JSON - exactly what an agent
    /// sends over MCP.
    pub fn run_command_from_json(
        &mut self,
        id: &str,
        args: serde_json::Value,
    ) -> Result<CommandOutput> {
        let command = registry::parse(CommandCall {
            id: id.to_owned(),
            args: Some(args),
        })?;
        self.run_boxed_command(command)
    }

    pub fn run_boxed_command(&mut self, command: Box<dyn Command>) -> Result<CommandOutput> {
        let name = command.display_name();
        match self.try_run_boxed_command(command)? {
            CommandCompletion::Done(output) => Ok(output),
            CommandCompletion::Unavailable { reason, .. } => {
                panic!("the command `{name}` is unavailable: {reason}")
            }
            CommandCompletion::Pending(_) => {
                unreachable!("`try_run_boxed_command` waits for a pending answer")
            }
        }
    }

    /// Runs one command as [`Self::run_command`] does, but answers its
    /// refusal instead of panicking: `Done` or `Unavailable`, never `Pending`.
    pub fn try_run_command(
        &mut self,
        command: impl Command + 'static,
    ) -> Result<CommandCompletion> {
        self.try_run_boxed_command(Box::new(command))
    }

    /// [`Self::try_run_command`], with the command spelled as JSON.
    pub fn try_run_command_from_json(
        &mut self,
        id: &str,
        args: serde_json::Value,
    ) -> Result<CommandCompletion> {
        let command = registry::parse(CommandCall {
            id: id.to_owned(),
            args: Some(args),
        })?;
        self.try_run_boxed_command(command)
    }

    pub fn try_run_boxed_command(
        &mut self,
        command: Box<dyn Command>,
    ) -> Result<CommandCompletion> {
        let mut answer = self.harness.state_mut().as_mut().unwrap().request(command);
        self.step();
        let completion = answer.try_recv().expect("the command ran in that frame")?;
        let CommandCompletion::Pending(handle) = completion else {
            self.settle();
            return Ok(completion);
        };
        let mut end = None;
        self.step_until("the command answered", |_| {
            end = handle.try_end();
            end.is_some()
        });
        self.settle();
        match end.unwrap() // unwrap() is safe: `step_until` returned once it was `Some`
        {
            TaskEnd::Done(output) => Ok(CommandCompletion::Done(output)),
            TaskEnd::Failed(error) => Err(error),
            TaskEnd::Cancelled => Err(user_error!("the command's task was cancelled").attach(tasks::Cancelled)),
        }
    }

    /// Runs a command that must succeed and hand back a UiNode.
    pub fn node(&mut self, command: impl Command + 'static) -> NodeId {
        match self.run_command(command).unwrap() {
            CommandOutput::Node(id) => id,
            other => panic!("expected a node, got {other:?}"),
        }
    }

    /// [`EditorState::apply_library_reload`], on the UI thread as the Main slice running it is:
    /// the test thread stands for the window's for the call.
    pub fn apply_library_reload(
        &mut self,
        changes: Vec<coollab_scenes::LibraryFileChange>,
        watch_failure: Option<Error>,
    ) {
        let _ui_thread = UiThreadScope::enter();
        (**self).apply_library_reload(changes, watch_failure);
    }

    /// The oldest error the editor surfaced that no test took yet. Taking
    /// it is what tells the harness it was expected. A test asserts on its
    /// `kind()` or an attachment, never on the message.
    pub fn take_error(&mut self) -> Option<Error> {
        (!self.surfaced_errors.is_empty()).then(|| self.surfaced_errors.remove(0))
    }

    /// Takes every error the editor surfaces carrying a `T`, from now on: a
    /// kind the test expects whenever it comes, about something else than
    /// what it tests.
    pub fn expect_errors_carrying<T: std::any::Any + Send + Sync>(&mut self) {
        self.expected.push(|error| error.find::<T>().is_some());
    }

    /// What the editor logged so far, as its log file would hold it.
    pub fn log(&self) -> String {
        self.log.text()
    }

    fn note_surfaced_error(&mut self) {
        let Some(editor) = self.harness.state_mut().as_mut() else {
            return;
        };
        let expected = &self.expected;
        self.surfaced_errors.extend(
            editor
                .errors
                .take_unclaimed()
                .into_iter()
                .map(|report| report.error)
                .filter(|error| !expected.iter().any(|is_expected| is_expected(error))),
        );
    }
}

impl Deref for TestEditor {
    type Target = EditorState;

    fn deref(&self) -> &EditorState {
        self.harness.state().as_ref().unwrap()
    }
}

impl DerefMut for TestEditor {
    fn deref_mut(&mut self) -> &mut EditorState {
        self.harness.state_mut().as_mut().unwrap()
    }
}

impl Drop for TestEditor {
    fn drop(&mut self) {
        // What the last frame surfaced too, not only what an earlier step
        // had already collected.
        self.note_surfaced_error();
        if std::thread::panicking() || !self.surfaced_errors.is_empty() {
            eprintln!(
                "--- the editor's log ---
{}--- end of the log ---",
                self.log()
            );
        }
        if !std::thread::panicking() && !self.surfaced_errors.is_empty() {
            panic!(
                "the editor surfaced errors the test did not expect: {:#?}",
                self.surfaced_errors
            );
        }
    }
}

/// Hands kittest's texture changes to the editor's own renderer, which
/// paints in `TestEditor::paint`. kittest gives each frame's
/// `textures_delta` to its renderer and drops it from `output()`, so without
/// this the editor's own paint (`window.screenshot`) misses the font atlas
/// and every image.
struct DeltaCollector(Arc<Mutex<egui::TexturesDelta>>);

impl egui_kittest::TestRenderer for DeltaCollector {
    fn handle_delta(&mut self, delta: &mut egui::TexturesDelta) {
        lock(&self.0).append(std::mem::take(delta));
    }
}

pub(crate) fn primary_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// The JSON a command answered; panics on any other answer, saying which.
pub fn json_answer(output: Result<CommandOutput>) -> serde_json::Value {
    match output {
        Ok(CommandOutput::Json(json)) => json,
        other => panic!("expected a JSON answer, got {other:?}"),
    }
}

fn is_text_field(node: &egui_kittest::kittest::AccessKitNode<'_>) -> bool {
    matches!(node.role(), Role::TextInput | Role::MultilineTextInput)
}
