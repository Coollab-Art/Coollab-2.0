//! Commands: everything a user can do, as data. Every button, shortcut,
//! canvas gesture and remote call issues one; nothing changes the editor
//! directly. That single funnel is what makes undo, the palette, scripting
//! and remote control complete - see the golden rule in `guidelines/editor.md`.
//!
//! Two vocabularies, deliberately: a [`Command`] is a user-invokable action
//! that may read the world, mint ids and open UI; an [`Edit`] is the atomic
//! document mutation it decomposes into. The undo history holds edits only -
//! re-running a command on redo would mint fresh ids and consult a nodes
//! library that may have changed since. The commands themselves live one per
//! file under `commands`, and are always written `commands::Foo`, because
//! `AddNode` names both a command and an edit. The decisions, and the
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
#[cfg(test)]
mod tests;

pub use history::History;
pub use palette::{Palette, PaletteRow};

use crate::document::{Document, Edit, NodeId, NodeIdMinter};
use crate::node_graph::{NodeGraphState, NodesMenuRequest};
use compiler_frontend::nodeslib::NodesLibrary;
use serde::Serialize;
use std::collections::BTreeSet;
use std::time::Duration;
use utils::Result;

/// One thing the user can do. Implemented once per action, one file each, in
/// `commands`.
pub trait Command {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput>;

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

/// What a command hands back to whoever issued it. `Nothing` for the many
/// commands that only act.
#[derive(Debug, PartialEq)]
pub enum CommandOutput {
    Nothing,
    Node(NodeId),
    Json(serde_json::Value),
    /// A PNG.
    Image(Vec<u8>),
}

// By hand, so an image goes over the wire as base64 text with its type named,
// which is what an HTTP client and an MCP client can both use as they are.
impl Serialize for CommandOutput {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use base64::Engine;
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        match self {
            CommandOutput::Nothing => {}
            CommandOutput::Node(id) => map.serialize_entry("node", id)?,
            CommandOutput::Json(value) => map.serialize_entry("value", value)?,
            CommandOutput::Image(png) => {
                map.serialize_entry("mime_type", "image/png")?;
                map.serialize_entry(
                    "image_base64",
                    &base64::engine::general_purpose::STANDARD.encode(png),
                )?;
            }
        }
        map.end()
    }
}

/// Where `view.screenshot` gets its pixels. A trait so the command layer
/// depends on "a preview can be read back", not on the runtime and the GPU -
/// which tests have none of.
pub trait PreviewSource {
    fn has_preview(&self) -> bool;
    /// The last rendered frame, PNG-encoded.
    fn preview_png(&mut self) -> Result<Vec<u8>>;
}

/// How the running server can be reached, for `coollab.status`. `None` until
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
#[derive(Debug, PartialEq)]
pub enum Availability {
    Available,
    Unavailable {
        /// What to do about it, not just what is wrong - "No node is
        /// selected: click one first", not "nothing selected".
        reason: String,
    },
}

/// How a command was answered: done, or refused with a reason the user or an
/// agent can act on. Refusal is a routine outcome, so it is not an `Err`.
#[derive(Debug, PartialEq)]
pub enum CommandOutcome {
    Done(CommandOutput),
    Unavailable { reason: String },
}

/// Consecutive commands whose keys are equal merge into one undo entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Coalesce {
    pub key: CoalesceKey,
    /// For gestures that have no release event - a mouse wheel sends discrete
    /// deltas and never says it is done - the idle time after which the next
    /// command starts a new entry instead of merging. `None` where a precise
    /// end-of-edit signal exists (`commands::EndEdit`), which is always better
    /// than a timeout.
    pub idle_timeout: Option<Duration>,
}

/// Names the *property being changed*, not the object and not the command:
/// moving a node and selecting it never merge, while every command that moves
/// the same set of nodes does.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
pub enum CoalesceKey {
    NodePositions(BTreeSet<NodeId>),
}

/// An error the editor is displaying, in the form a client can read.
#[derive(Clone, Debug)]
pub struct ReportedError {
    pub message: String,
    /// A bug on our side rather than something the user can fix - see
    /// `166-Internal Errors.md`.
    pub is_internal: bool,
}

impl ReportedError {
    pub fn of(error: &utils::Error) -> Self {
        Self {
            message: error.to_string(),
            is_internal: utils::is_internal(error),
        }
    }
}

/// Everything a command may touch. Built once per command by the app; the
/// history is reachable only through the methods below, so a command cannot
/// bypass the entry being recorded for it.
pub struct CommandContext<'a> {
    pub document: &'a mut Document,
    pub library: &'a NodesLibrary,
    pub node_graph: &'a mut NodeGraphState,
    pub nodes_menu_request: &'a mut Option<NodesMenuRequest>,
    pub palette: &'a mut Palette,
    pub node_ids: &'a mut NodeIdMinter,
    /// What `view.screenshot` reads.
    pub preview: &'a mut dyn PreviewSource,
    /// How the HTTP server can be reached, for `coollab.status`.
    pub server: Option<ServerInfo>,
    /// What the preview is showing over the last frame, if anything went
    /// wrong - a snapshot rather than a borrow, since running a command may
    /// replace it. Reported by `coollab.status`, so a client driving the
    /// editor sees the same failure the user does.
    pub last_error: Option<ReportedError>,
    /// For measuring a node before it exists (`Canvas::measure_node`) and
    /// for the clock coalescing runs on. An egui `Ui`, so commands execute
    /// inside the frame, after the widgets that issued them.
    pub ui: &'a mut egui::Ui,
    history: &'a mut History,
}

impl<'a> CommandContext<'a> {
    // Independent handles into the app, not a configuration to bundle.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        document: &'a mut Document,
        library: &'a NodesLibrary,
        node_graph: &'a mut NodeGraphState,
        nodes_menu_request: &'a mut Option<NodesMenuRequest>,
        palette: &'a mut Palette,
        node_ids: &'a mut NodeIdMinter,
        preview: &'a mut dyn PreviewSource,
        server: Option<ServerInfo>,
        last_error: Option<ReportedError>,
        ui: &'a mut egui::Ui,
        history: &'a mut History,
    ) -> Self {
        Self {
            document,
            library,
            node_graph,
            nodes_menu_request,
            palette,
            node_ids,
            preview,
            server,
            last_error,
            ui,
            history,
        }
    }

    /// Applies an edit to the document and records its inverse in the entry
    /// being built. The only way a command changes the document.
    pub fn apply(&mut self, edit: Edit) -> Result<()> {
        let inverse = edit.apply(self.document)?;
        self.history.record(inverse);
        Ok(())
    }

    /// Runs another command as part of this one, so its edits land in the
    /// same undo entry. A composite recurses through *this*, never through
    /// [`execute`] - which is how "one top-level command = one undo entry"
    /// holds without any flag.
    pub fn execute_in_current_history_entry(
        &mut self,
        command: Box<dyn Command>,
    ) -> Result<CommandOutcome> {
        if let Availability::Unavailable { reason } = command.availability(self) {
            return Ok(CommandOutcome::Unavailable { reason });
        }
        command.execute(self).map(CommandOutcome::Done)
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Steps the document back one entry. Nothing to record: the edits undo
    /// applies are not new work, and the entry they came from moves to the
    /// redo stack.
    pub fn undo(&mut self) -> Result<()> {
        self.history.undo(self.document)
    }

    pub fn redo(&mut self) -> Result<()> {
        self.history.redo(self.document)
    }

    /// The edit-done signal: the next command with this key starts a new
    /// entry instead of merging.
    pub fn break_coalescing(&mut self, key: &CoalesceKey) {
        self.history.break_coalescing(key);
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
pub fn execute(command: Box<dyn Command>, ctx: &mut CommandContext) -> Result<CommandOutcome> {
    let coalesce = command.coalesce();
    let now = ctx.now_in_seconds();
    ctx.history.begin_entry();
    match ctx.execute_in_current_history_entry(command) {
        Ok(outcome) => {
            ctx.history.commit_entry(coalesce, now);
            Ok(outcome)
        }
        Err(error) => {
            ctx.history.rollback_entry(ctx.document)?;
            Err(error)
        }
    }
}

/// Where widgets and the canvas put the commands they issue, for the app to
/// run once the frame's UI is built. Widgets never hold the history or the
/// document - they hold this.
#[derive(Default)]
pub struct CommandQueue(Vec<Box<dyn Command>>);

impl CommandQueue {
    pub fn push(&mut self, command: impl Command + 'static) {
        self.0.push(Box::new(command));
    }

    pub fn push_boxed(&mut self, command: Box<dyn Command>) {
        self.0.push(command);
    }

    pub fn drain(&mut self) -> Vec<Box<dyn Command>> {
        std::mem::take(&mut self.0)
    }
}
