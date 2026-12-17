//! Commands: everything a user can do, as data. Every button, shortcut,
//! canvas gesture and remote call issues one; nothing changes the editor
//! directly. That single funnel is what makes undo, the palette, scripting
//! and remote control complete - see the golden rule in `guidelines/editor.md`.
//!
//! Two vocabularies, deliberately: a [`Command`] is a user-invokable action
//! that may read the world, mint ids and open UI; an [`Edit`] is the atomic
//! document mutation it decomposes into. Undo walks back edits, never
//! commands - re-running a command on redo would mint fresh ids and consult a
//! scene library that may have changed since. The commands themselves live one
//! per file under `commands`, in a module per group, and are always written
//! with their path (`commands::graph::AddNode`), because `AddNode` names both a
//! command and an edit. The decisions, and the
//! alternatives they beat: `177-Command and Edit.md`.

pub mod commands;
mod history;
pub mod keymap;
mod palette;
pub mod registry;
pub(crate) mod schema;
// Native only: sockets, a thread and a session file. Nothing above it may
// depend on it, so the rest of the editor stays buildable for a browser.
#[cfg(not(target_arch = "wasm32"))]
pub mod server;

pub use history::{EntryStamp, History, StampedEntry};
pub use palette::{Palette, PaletteRow};

use crate::command::commands::table::RowAt;
use crate::controllers::Controllers;
use crate::document::{
    AuthoredIdMinter, Changes, Document, Edit, HolderId, MappingId, NodeId, ParticleChanges,
    SceneId, TableAt,
};
use crate::errors::Errors;
use crate::feedback::Feedback;
use crate::frame_times::EditorFrameTimes;
use crate::image_export_dialog::ImageExportDialog;
use crate::logging::LogSession;
use crate::node_graph::{NodeGraphState, NodesMenuRequest};
use crate::preview_capture::CaptureRequest;
use crate::preview_png::{GraphPng, WindowCapture, WindowCaptureSender};
use crate::preview_profile::PreviewProfile;
use crate::project::{Origins, Projects};
use crate::quit::Quit;
use crate::resource_monitor::ResourceMonitor;
use crate::scope_recordings::ScopeRecordings;
use crate::settings::Settings;
use crate::switchers_shown::SwitchersShown;
use crate::toasts::Toasts;
use crate::ui_tree::{UiTreeRequest, WidgetQuery};
use coollab_formats::BandId;
use coollab_scenes::SceneLibrary;
use egui::Ui;
use egui_noodle::InPin;
use runtime::{CounterSnapshot, LiveClock, ValueKey};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};
use slots::SlotId;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::take;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskKey, Tasks,
    UserCancel, Visibility, WhenUnwanted,
};
use tokio::sync::oneshot;
use utils::{Error, Result, ResultExt, internal_error};
use winit::window::Window;

/// One thing the user can do. Implemented once per action, one file each, in
/// `commands`, together with its [`StaticRisk`].
pub trait Command: DynRisk {
    /// Almost always `Done`, via `.into()` on the output; `Pending` for a
    /// command whose answer only exists later.
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion>;

    /// Whether it can run now, and if not, what to do about it.
    fn availability(&self, ctx: &CommandContext) -> Availability;

    /// Short label for the palette row. Not stored in the history, which
    /// keeps no labels.
    fn display_name(&self) -> String;

    /// `Some` for a command that arrives as a stream - one per frame of a
    /// drag, one per arrow-key repeat - so consecutive ones merge into a
    /// single undo entry. Every structural command answers `None`.
    fn coalesce(&self) -> Option<Coalesce>;
}

/// What a command can cost the user, known without building one - which is
/// all the registry has.
pub trait StaticRisk {
    const RISK: Risk;
}

/// [`StaticRisk::RISK`] on a `dyn Command`, which a const cannot be read
/// from.
pub trait DynRisk {
    fn risk(&self) -> Risk;
}

impl<T: StaticRisk> DynRisk for T {
    fn risk(&self) -> Risk {
        T::RISK
    }
}

/// What running a command can cost the user, from nothing to something lost.
/// A command declares the first variant that holds, from the top. Each
/// consumer reads one: only `Undoable` commands may be steps of
/// `history.batch` (`183-Batch Steps and Outputs.md`), and MCP clients get
/// `ReadOnly` as `readOnlyHint` and `Destructive` as `destructiveHint`.
///
/// It belongs to the command's type, read without building one, so a command
/// whose risk would depend on its arguments is two commands instead:
/// `render.export_image` and `render.export_image_and_overwrite`. See
/// `190-Command Risk.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    /// A query: answers something - the document, a screenshot, the
    /// editor's status - and changes nothing.
    ReadOnly,
    /// Through edits the undo history records, so Ctrl+Z reverts it.
    Undoable,
    /// Changes what undo does not record, but loses nothing: the undo history
    /// itself, an open menu, a debug option, a file written where there was
    /// none.
    NonDestructive,
    /// May lose something - replaces a file.
    Destructive,
}

/// A command's id, spelled from its file by the registry: what a button or a
/// key binding names the command by, via its type.
pub trait CommandId {
    const ID: &'static str;
}

/// The value a command hands back to whoever issued it. `Nothing` for the
/// many commands that only act. How the call itself ended is a
/// [`CommandCompletion`], which carries this once it is done. `Clone`
/// because a pending answer is a task's output, which every handle to the
/// task gets a copy of.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandOutput {
    Nothing,
    Node(NodeId),
    Json(serde_json::Value),
    /// A PNG.
    Image(Vec<u8>),
    /// One output per step of `history.batch`, in order.
    Batch(Vec<CommandOutput>),
}

// By hand, so an image goes over the wire as base64 text with its type named,
// which is what an HTTP client and an MCP client can both use as they are.
impl Serialize for CommandOutput {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        use base64::Engine;
        use serde::ser::{SerializeMap, SerializeSeq};
        match self {
            CommandOutput::Nothing => serializer.serialize_none(),
            CommandOutput::Node(id) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("node", id)?;
                map.end()
            }
            CommandOutput::Json(value) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("value", value)?;
                map.end()
            }
            CommandOutput::Image(png) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("mime_type", "image/png")?;
                map.serialize_entry(
                    "image_base64",
                    &base64::engine::general_purpose::STANDARD.encode(png),
                )?;
                map.end()
            }
            CommandOutput::Batch(outputs) => {
                let mut sequence = serializer.serialize_seq(Some(outputs.len()))?;
                for output in outputs {
                    sequence.serialize_element(output)?;
                }
                sequence.end()
            }
        }
    }
}

/// Where `preview.screenshot` gets its pixels, and what the `preview.*`
/// commands ask of the preview. A trait so the command layer depends on "a
/// preview can be read back", not on the runtime.
pub trait PreviewSource {
    fn has_preview(&self) -> bool;
    /// Whether a compile has landed.
    fn has_simulation(&self) -> bool;
    /// Whether a GPU crash paused it, until `preview.resume_after_gpu_crash`.
    fn is_paused_by_a_gpu_crash(&self) -> bool;
    /// Renders it again, paused by a GPU crash.
    fn resume_after_a_gpu_crash(&mut self);
    /// The clock the preview plays on.
    fn clock(&self) -> &LiveClock;
    /// The clock the preview plays on, which the playback commands move.
    fn clock_mut(&mut self) -> &mut LiveClock;
    /// Whether the preview's simulation reads the value `key`.
    fn reads_value(&self, key: &ValueKey) -> bool;
    /// The task that hands back a PNG of the last rendered frame, whose
    /// readback is submitted now.
    fn last_frame(&mut self) -> Result<GraphPng>;
    /// What the preview's runtime counted since launch.
    fn counter_snapshot(&self) -> CounterSnapshot;
    /// What each layer of the Switchers it runs shows after its last step.
    fn switchers_shown(&self) -> &SwitchersShown;
}

/// How the running server can be reached, for `process.status`. `None` until
/// it is listening.
#[derive(Clone, Copy, Debug)]
pub struct ServerInfo {
    pub port: u16,
    pub launched_at_unix_seconds: u64,
    /// The executable's modification time - *when this binary was built*, which
    /// is the thing a driver checks before it spends an hour talking to a stale
    /// one. Read from the file by the server, since `command/` may not touch
    /// the filesystem. `None` if it could not be read.
    pub executable_built_at_unix_seconds: Option<u64>,
}

/// Whether a command can run now. Not a `Result`: being unavailable is a
/// routine answer the palette greys a row with, not a failure.
#[derive(Clone, Debug, PartialEq)]
pub enum Availability {
    Available,
    Unavailable {
        /// What to do about it, not just what is wrong - "No node is
        /// selected: click one first", not "nothing selected". A
        /// [`Refusal::NothingToDo`]'s may only say what is missing: "nothing
        /// to undo".
        reason: String,
        refusal: Refusal,
    },
}

/// Whether the user who ran an unavailable command is told why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Something stands in the way: the editor toasts the reason.
    Blocked,
    /// There is nothing for it to act on: an empty undo stack, an empty
    /// selection. A user pressing its shortcut expects nothing to happen, so
    /// the editor stays silent; an agent still reads the reason.
    NothingToDo,
}

/// Why a command cannot run now: what is wrong, then what to do about it,
/// the error's fixes.
impl From<&Error> for Availability {
    fn from(error: &Error) -> Self {
        let mut reason = error.to_string();
        for fix in error.fixes() {
            reason.push_str(" - ");
            reason.push_str(fix);
        }
        Availability::unavailable(reason)
    }
}

/// Available when `result` is `Ok`, else unavailable for its error.
impl<T> From<&Result<T>> for Availability {
    fn from(result: &Result<T>) -> Self {
        match result {
            Ok(_) => Availability::Available,
            Err(error) => Availability::from(error),
        }
    }
}

impl Availability {
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Availability::Unavailable {
            reason: reason.into(),
            refusal: Refusal::Blocked,
        }
    }

    pub fn nothing_to_do(reason: impl Into<String>) -> Self {
        Availability::Unavailable {
            reason: reason.into(),
            refusal: Refusal::NothingToDo,
        }
    }

    /// `then`'s answer when this one is available, else this one: the first
    /// reason a command cannot run.
    pub fn and_then(self, then: impl FnOnce() -> Availability) -> Availability {
        match self {
            Availability::Available => then(),
            unavailable @ Availability::Unavailable { .. } => unavailable,
        }
    }
}

/// How a call ended - the state of the call, where a [`CommandOutput`] is the
/// value it hands back. Refusal is a routine outcome, so it is not an `Err`.
/// See `186-Editor Server on rmcp.md`.
#[derive(Debug)]
pub enum CommandCompletion {
    Done(CommandOutput),
    /// Answered later, by the task the command started: `window.screenshot`
    /// after the next paint, an export once its file is written. The handle
    /// is the caller's interest in it: dropping it withdraws that interest,
    /// which ends an answer nobody waits for (a `WhenUnwanted::Cancel` task)
    /// and leaves a job running (`Continue`). See `192-Task System.md`.
    Pending(TaskHandle<CommandOutput>),
    /// Refused, with a reason the user or an agent can act on.
    Unavailable {
        reason: String,
        refusal: Refusal,
    },
}

impl From<CommandOutput> for CommandCompletion {
    fn from(output: CommandOutput) -> Self {
        CommandCompletion::Done(output)
    }
}

/// A command's answer that a later frame produces: the UI tree of the next
/// frame, a click in the one after. The task is the answer's
/// registry citizen; the frame loop holds the [`FrameAnswerSender`] and
/// answers it when the frame has run.
#[derive(Debug)]
pub struct FrameAnswer {
    /// What `display_name` said: shown in the monitor.
    what: String,
    output: oneshot::Receiver<Result<CommandOutput>>,
}

/// What answers a [`FrameAnswer`], held by whoever does the work.
#[derive(Debug)]
pub struct FrameAnswerSender(oneshot::Sender<Result<CommandOutput>>);

impl FrameAnswerSender {
    /// Nobody waits for the answer any more: the task was cancelled - its
    /// client cancelled or hung up. Check it before doing the work.
    pub fn is_abandoned(&self) -> bool {
        self.0.is_closed()
    }

    pub fn send(self, output: Result<CommandOutput>) {
        // An abandoned answer has nobody to reach, which is fine.
        let _ = self.0.send(output);
    }
}

impl Task for FrameAnswer {
    type Output = CommandOutput;

    fn name(&self) -> String {
        self.what.clone()
    }

    /// A client is waiting on it.
    fn family(&self) -> Family {
        Family::Awaited
    }

    /// Polled by the UI thread, which is also where the answer comes from.
    fn lane(&self) -> Lane {
        Lane::Main
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// An answer nobody waits for is not worth the frame's work.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        self.output.await.unwrap_or_else(|_| {
            Err(internal_error!(
                "a command's frame answer was dropped without an answer"
            ))
        })
    }
}

/// Where the answer to a command issued from outside the UI goes - a client's
/// over HTTP, a test's - once the frame that runs it has.
pub struct Reply(oneshot::Sender<Result<CommandCompletion>>);

/// The other end of a [`Reply`].
pub type Answer = oneshot::Receiver<Result<CommandCompletion>>;

impl Reply {
    pub fn new() -> (Self, Answer) {
        let (sender, receiver) = oneshot::channel();
        (Self(sender), receiver)
    }

    pub fn send(self, completion: Result<CommandCompletion>) {
        // The caller gave up waiting: nobody to answer any more.
        let _ = self.0.send(completion);
    }
}

/// Consecutive commands whose keys are equal merge into one undo entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Coalesce {
    pub key: CoalesceKey,
    /// For gestures that have no release event - a mouse wheel sends discrete
    /// deltas and never says it is done - the idle time after which the next
    /// command starts a new entry instead of merging. `None` where a precise
    /// end-of-edit signal exists (`commands::history::EndEntry`), which is always better
    /// than a timeout.
    pub idle_timeout: Option<Duration>,
}

/// Names the *property being changed*, not the object and not the command:
/// moving a node and selecting it never merge, while every command that moves
/// the same set of nodes does.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
pub enum CoalesceKey {
    NodePositions(BTreeSet<NodeId>),
    /// The value set on an input, by its slot.
    SlotValue {
        holder: HolderId,
        slot: SlotId,
    },
    /// The conversion of the wire into this input.
    WireConversion(#[schemars(with = "schema::InPin")] InPin<NodeId>),
    /// How the value of a Value or an Input UiNode is edited.
    EditingSpec(NodeId),
    /// What a UiNode places renders at, times the render size.
    ResolutionScale(NodeId),
    /// What an authored scene renders at, times its render size.
    SceneResolutionScale(SceneId),
    /// What a controller mapping does: a drag of its range.
    ControllerMapping(MappingId),
    /// How fast the preview plays the project.
    PlaybackSpeed,
    /// A row of a table: a drag of a key moves its position and its value at once, one undo
    /// entry.
    TableRow {
        table: TableAt,
        row: RowAt,
    },
    /// The frequencies a band of an Audio Levels UiNode reads: a drag of one of its edges sets
    /// its center and its width at once, one undo entry.
    BandSpan {
        node: NodeId,
        band: BandId,
    },
}

impl CoalesceKey {
    /// The key of the value of the input `slot` of `holder`, whatever sets it: its widget or a
    /// controller.
    pub fn slot_value(holder: HolderId, slot: &SlotId) -> Self {
        CoalesceKey::SlotValue {
            holder,
            slot: slot.clone(),
        }
    }
}

/// Everything a command may touch. Built once per command by the app; the
/// history is reachable only through the methods below, so a command cannot
/// bypass the entry being recorded for it.
pub struct CommandContext<'a> {
    pub document: &'a mut Document,
    pub library: &'a SceneLibrary,
    pub node_graph: &'a mut NodeGraphState,
    pub nodes_menu_request: &'a mut Option<NodesMenuRequest>,
    pub palette: &'a mut Palette,
    pub image_export_dialog: &'a mut ImageExportDialog,
    pub node_ids: &'a mut AuthoredIdMinter,
    /// What the `preview.*` commands read.
    pub preview: &'a mut dyn PreviewSource,
    /// Where closing the editor stands, which `process.quit` moves on.
    pub quit: &'a mut Quit,
    /// The feedback dialog and the About window.
    pub feedback: &'a mut Feedback,
    /// The user's and the machine's settings, for the `*_settings.*` commands.
    pub settings: &'a mut Settings,
    /// How the HTTP server can be reached, for `process.status`.
    pub server: Option<ServerInfo>,
    /// The task system, for the `tasks.*` commands and for a command that
    /// starts background work.
    pub tasks: &'a Tasks,
    /// Where a command reports what went wrong, and what `errors.list`
    /// reads, so a client driving the editor sees the same failures the
    /// user does.
    pub errors: &'a mut Errors,
    /// What the user is told in passing: a command tells them what it did
    /// beyond what was asked with a notice, which neither undo nor redo
    /// shows again.
    pub toasts: &'a mut Toasts,
    /// Where this session logs, for the `log.*` commands. `None` when it
    /// only logs to the console.
    pub log: Option<&'a LogSession>,
    /// The timing scopes' recordings, for the `profiler.*` commands.
    pub scope_recordings: &'a mut ScopeRecordings,
    /// What the GPU, the cache and the process hold, sampled, for
    /// `runtime.read_resources`.
    pub resource_monitor: &'a ResourceMonitor,
    /// What the preview's ops and UiNodes cost, for
    /// `profiler.read_preview_costs`.
    pub preview_profile: &'a PreviewProfile,
    /// What the editor's frames took.
    pub frame_times: &'a EditorFrameTimes,
    /// Recompile the preview once this frame's commands have run.
    pub recompile_requested: bool,
    /// Reset the preview's time once this frame's commands have run.
    pub restart_requested: bool,
    /// The Events of the preview's simulation to trigger once this frame's
    /// commands have run, for its next step.
    pub events_to_trigger: Vec<ValueKey>,
    /// `window.screenshot`s waiting for this frame to be painted.
    window_captures: Vec<WindowCaptureSender>,
    /// `window.ui_tree`s and `window.click`s waiting for the next frame's
    /// description of the UI.
    ui_tree_requests: Vec<UiTreeRequest>,
    /// `gpu.capture_frames`, waiting for the preview's next frames.
    capture_requests: Vec<CaptureRequest>,
    /// For measuring a UiNode before it exists (`Canvas::measure_node`) and
    /// for the clock coalescing runs on. An egui `Ui`, so commands execute
    /// inside the frame, after the widgets that issued them.
    pub ui: &'a mut Ui,
    /// The open project. Switching to another is a task's, once it has read
    /// the folder; settling a conflict changes its session.
    pub projects: &'a mut Projects,
    /// What the files the project's scenes came from hold now: the updates
    /// they offer.
    pub origins: &'a Origins,
    /// What the OS file picker is modal to. `None` without a window.
    pub dialog_parent: Option<&'a Window>,
    /// The controllers heard, for the `controllers.*` commands learning a
    /// mapping or moving the virtual controller.
    pub controllers: &'a mut Controllers,
    history: &'a mut History,
    /// What the edits of the command being executed may change of the
    /// particle scenes' systems: resolved once they are all made.
    particle_changes: ParticleChanges,
}

impl<'a> CommandContext<'a> {
    #[expect(
        clippy::too_many_arguments,
        reason = "independent handles into the app, not a configuration to bundle"
    )]
    pub fn new(
        document: &'a mut Document,
        library: &'a SceneLibrary,
        node_graph: &'a mut NodeGraphState,
        nodes_menu_request: &'a mut Option<NodesMenuRequest>,
        palette: &'a mut Palette,
        image_export_dialog: &'a mut ImageExportDialog,
        node_ids: &'a mut AuthoredIdMinter,
        preview: &'a mut dyn PreviewSource,
        quit: &'a mut Quit,
        feedback: &'a mut Feedback,
        settings: &'a mut Settings,
        server: Option<ServerInfo>,
        tasks: &'a Tasks,
        errors: &'a mut Errors,
        toasts: &'a mut Toasts,
        log: Option<&'a LogSession>,
        scope_recordings: &'a mut ScopeRecordings,
        resource_monitor: &'a ResourceMonitor,
        preview_profile: &'a PreviewProfile,
        frame_times: &'a EditorFrameTimes,
        ui: &'a mut Ui,
        projects: &'a mut Projects,
        origins: &'a Origins,
        dialog_parent: Option<&'a Window>,
        controllers: &'a mut Controllers,
        history: &'a mut History,
    ) -> Self {
        Self {
            document,
            library,
            node_graph,
            nodes_menu_request,
            palette,
            image_export_dialog,
            node_ids,
            preview,
            quit,
            feedback,
            settings,
            server,
            tasks,
            errors,
            toasts,
            log,
            scope_recordings,
            resource_monitor,
            preview_profile,
            frame_times,
            recompile_requested: false,
            restart_requested: false,
            events_to_trigger: Vec::new(),
            window_captures: Vec::new(),
            ui_tree_requests: Vec::new(),
            capture_requests: Vec::new(),
            ui,
            projects,
            origins,
            dialog_parent,
            controllers,
            history,
            particle_changes: ParticleChanges::default(),
        }
    }

    /// Applies an edit to the document, as part of the entry being built.
    /// The only way a command changes the document.
    pub fn apply(&mut self, edit: Edit) -> Result<()> {
        (self.document).note_particle_change(&edit, &mut self.particle_changes);
        edit.apply(self.document)
    }

    /// Makes the document hold the UiNodes each graph owns and the tables of its UiNodes' inputs
    /// (`Document::converge_placements_and_tables`), in the command's undo entry, whichever
    /// command changed what they depend on.
    fn converge_placements_and_tables(&mut self) -> Result<()> {
        let changes = &mut self.particle_changes;
        let mut apply = |document: &mut Document, edit: Edit| {
            document.note_particle_change(&edit, changes);
            edit.apply(document)
        };
        (self.document).converge_placements_and_tables(Some(self.library), &mut apply)
    }

    /// Settles what the command's edits leave the particle scenes, once
    /// they are all made, in its undo entry: the filters UiNodes hold and do
    /// not take cleared, and the conflicts resolved - the UiNodes it placed,
    /// enabled, turned a toggle on or changed the rule of win, the others'
    /// toggles turned off or the others disabled - with a notice listing
    /// each (`Document::settle_particle_changes`).
    fn settle_particle_changes(&mut self) -> Result<()> {
        let changes = take(&mut self.particle_changes);
        let notices = (self.document).settle_particle_changes(&changes, |document, edits| {
            edits.into_iter().try_for_each(|edit| edit.apply(document))
        })?;
        for notice in notices {
            self.toasts.notice(notice);
        }
        Ok(())
    }

    /// Runs another command as part of this one, so its edits land in the
    /// same undo entry. A composite recurses through *this*, never through
    /// [`execute`] - which is how "one top-level command = one undo entry"
    /// holds without any flag.
    pub fn execute_in_current_history_entry(
        &mut self,
        command: Box<dyn Command>,
    ) -> Result<CommandCompletion> {
        match command.availability(self) {
            Availability::Available => command.execute(self),
            Availability::Unavailable { reason, refusal } => {
                Ok(CommandCompletion::Unavailable { reason, refusal })
            }
        }
    }

    /// The window as this frame paints it, which does not exist yet: answered
    /// with an `Image` after that paint.
    /// See `182-Window and Preview Screenshots.md`.
    pub fn defer_window_capture(&mut self) -> Result<CommandCompletion> {
        let (capture, sender) = WindowCapture::new();
        let handle = self.tasks.spawn(capture)?;
        self.window_captures.push(sender);
        Ok(CommandCompletion::Pending(handle))
    }

    /// The UI as the next frame draws it - the first one drawn after the
    /// commands before this one ran: answered with its described tree.
    pub fn defer_ui_tree_describe(&mut self, what: &str) -> Result<CommandCompletion> {
        let (reply, pending) = self.frame_answer(what)?;
        self.ui_tree_requests.push(UiTreeRequest::Describe(reply));
        Ok(pending)
    }

    /// The preview's frames after the next `frames_from_now`, `count` of them,
    /// each captured in the graphics debugger: answered once they are.
    pub fn capture_preview_frames(
        &mut self,
        frames_from_now: u32,
        count: u32,
    ) -> Result<CommandCompletion> {
        let (reply, pending) = self.frame_answer("Capture the preview's frames")?;
        self.capture_requests.push(CaptureRequest {
            frames_from_now,
            count,
            reply,
        });
        Ok(pending)
    }

    /// What the frame's commands asked to capture, for the preview to do.
    pub fn take_capture_requests(&mut self) -> Vec<CaptureRequest> {
        take(&mut self.capture_requests)
    }

    /// The `window.screenshot`s the frame's commands asked for, for its
    /// paint to answer.
    pub fn take_window_captures(&mut self) -> Vec<WindowCaptureSender> {
        take(&mut self.window_captures)
    }

    /// The UI descriptions and clicks the frame's commands asked for.
    pub fn take_ui_tree_requests(&mut self) -> Vec<UiTreeRequest> {
        take(&mut self.ui_tree_requests)
    }

    /// Found in the next frame's tree, clicked in the frame after it, and
    /// answered once that one has run.
    pub fn defer_click(&mut self, what: &str, widget: WidgetQuery) -> Result<CommandCompletion> {
        let (reply, pending) = self.frame_answer(what)?;
        self.ui_tree_requests
            .push(UiTreeRequest::Click { widget, reply });
        Ok(pending)
    }

    /// Starts the task that carries an answer a later frame produces, named
    /// `what` in the monitor, and hands back the sender the frame answers
    /// through.
    fn frame_answer(&self, what: &str) -> Result<(FrameAnswerSender, CommandCompletion)> {
        let (sender, output) = oneshot::channel();
        let handle = self.tasks.spawn(FrameAnswer {
            what: what.to_owned(),
            output,
        })?;
        Ok((
            FrameAnswerSender(sender),
            CommandCompletion::Pending(handle),
        ))
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn last_history_entry(&self) -> EntryStamp {
        self.history.last_entry()
    }

    /// Steps the document back one entry, and returns the UiNodes it touched.
    /// Not an entry of its own: the entry moves to the redo stack.
    pub fn undo(&mut self) -> Result<Changes> {
        let changes = self.history.undo(self.document)?;
        self.converge_after_a_step()?;
        Ok(changes)
    }

    pub fn redo(&mut self) -> Result<Changes> {
        let changes = self.history.redo(self.document)?;
        self.converge_after_a_step()?;
        Ok(changes)
    }

    /// An undo or redo step brings a UiNode back as its entry left it: without what was made
    /// off the history since - a table, a placement nested in an input or held off the canvas -,
    /// its interface ready only later (`Document::converge_placements_and_tables_unrecorded`).
    fn converge_after_a_step(&mut self) -> Result<()> {
        (self.document)
            .converge_placements_and_tables_unrecorded(Some(self.library))
            .context("placing what the nodes the step brought back hold")
    }

    /// The edit-done signal: the next command with this key starts a new
    /// entry instead of merging.
    pub fn break_coalescing(&mut self, key: &CoalesceKey) {
        self.history.break_coalescing(key);
    }

    /// The gesture the last command joined: see [`History::gesture`].
    pub fn gesture(&self) -> Option<u64> {
        self.history.gesture()
    }

    /// egui's clock, in seconds. Not `Instant`, which has no monotonic clock
    /// on wasm.
    pub fn now_in_seconds(&self) -> f64 {
        self.ui.input(|input| input.time)
    }
}

/// Runs a top-level command: opens a history entry, runs the command, commits
/// the entry - or rolls its edits back if the command failed part-way, so a
/// failed batch leaves the document untouched. One call, one undo entry.
pub fn execute(command: Box<dyn Command>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
    // What it would edit is the placeholder the opening project replaces.
    if ctx.projects.current.is_none() && command.risk() == Risk::Undoable {
        return Ok(CommandCompletion::Unavailable {
            reason: "the project is still opening".to_owned(),
            refusal: Refusal::Blocked,
        });
    }
    let coalesce = command.coalesce();
    let now = ctx.now_in_seconds();
    ctx.history.begin_entry(ctx.document, coalesce, now)?;
    ctx.particle_changes = ParticleChanges::default();
    // A change of a particle scene's system ends with its conflicts
    // resolved and the filters it leaves untaken cleared, whichever command
    // made it.
    let executed = ctx
        .execute_in_current_history_entry(command)
        .and_then(|outcome| {
            // First, so the renderers it holds in particle scenes are settled with it.
            ctx.converge_placements_and_tables()?;
            ctx.settle_particle_changes()?;
            Ok(outcome)
        });
    match executed {
        Ok(outcome) => {
            ctx.history.commit_entry(ctx.document)?;
            Ok(outcome)
        }
        Err(error) => {
            // A failed rollback keeps the failure it rolls back, which is lost otherwise.
            match ctx.history.rollback_entry(ctx.document) {
                Ok(()) => Err(error),
                Err(rollback) => Err(Error::with_children(
                    "a command failed, and rolling back its edits failed too",
                    vec![error, rollback.context("rolling back its edits")],
                )),
            }
        }
    }
}

/// A command a button shows: its id, and a hash of its arguments when it
/// takes some.
type ShownKey = (&'static str, Option<u64>);

/// Where widgets and the canvas put the commands they issue, for the app to
/// run once the frame's UI is built. Widgets never hold the history or the
/// document - they hold this.
///
/// Also whether the commands a button shows can run, so the button can be
/// greyed: a widget can't ask the editor, so the buttons drawn this frame
/// are judged once the frame's commands have run, and read back on the next.
#[derive(Default)]
pub struct CommandQueue {
    commands: Vec<Box<dyn Command>>,
    /// The commands a button showed this frame, to judge.
    shown: Vec<(ShownKey, Box<dyn Command>)>,
    /// What the last judging found.
    availability: HashMap<ShownKey, Availability>,
}

impl CommandQueue {
    pub fn push(&mut self, command: impl Command + 'static) {
        self.commands.push(Box::new(command));
    }

    pub fn push_boxed(&mut self, command: Box<dyn Command>) {
        self.commands.push(command);
    }

    pub fn drain(&mut self) -> Vec<Box<dyn Command>> {
        take(&mut self.commands)
    }

    /// A button shows the argument-less command `C`: judge whether it can
    /// run, for the next frame. `None` until it has been judged once.
    pub fn shown<C: Command + CommandId + Default + 'static>(&mut self) -> Option<&Availability> {
        self.judge_next((C::ID, None), Box::new(C::default()))
    }

    /// [`Self::shown`] for a command taking arguments, judged with them.
    pub fn shown_with<C: Command + CommandId + Hash + 'static>(
        &mut self,
        command: C,
    ) -> Option<&Availability> {
        let mut hasher = DefaultHasher::new();
        command.hash(&mut hasher);
        self.judge_next((C::ID, Some(hasher.finish())), Box::new(command))
    }

    fn judge_next(&mut self, key: ShownKey, command: Box<dyn Command>) -> Option<&Availability> {
        self.shown.push((key, command));
        self.availability.get(&key)
    }

    /// Judges the commands shown this frame. Returns whether one changed,
    /// for the buttons to be drawn again.
    pub fn judge_shown(&mut self, ctx: &CommandContext) -> bool {
        let mut changed = false;
        for (key, command) in take(&mut self.shown) {
            let availability = command.availability(ctx);
            if self.availability.get(&key) != Some(&availability) {
                self.availability.insert(key, availability);
                changed = true;
            }
        }
        changed
    }
}
