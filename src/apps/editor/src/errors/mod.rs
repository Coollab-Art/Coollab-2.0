//! Where every error the editor surfaces goes through - the one sink. It
//! records them (a toast for a one-off, which `toasts` draws; an overlay or
//! a badge for an ongoing condition), logs each once, and keeps the
//! session's history for the Errors window. Nothing else in the editor logs
//! an error or a warning.
//!
//! A one-off is a [`Errors::report`]: a command that failed, an export that
//! did not land. An ongoing condition is a status, [`Errors::set_status`],
//! that its owner clears when the cause is fixed: the compile error over the
//! preview goes away with the edit that fixes it, not with the next
//! unrelated error. See `204-Error Reporting.md`.
//!
//! `main` creates the sink right after the log and reports into it as each
//! startup failure happens, so it is logged even when the editor then fails
//! to start; `EditorEnvironment::errors` hands it to the editor, which shows
//! it first. The sink asks egui for a frame whenever what it shows changes:
//! an error from a task while the app is idle would otherwise wait for the
//! pointer to move.

mod widget;
mod window;

pub use widget::{highlight_nodes, show_error_body, show_location_link, take_highlighted_nodes};
pub use window::{show_errors_menu, show_errors_window};

use crate::document::{AssetId, Document, HolderId, MappingId, NodeId};
use crate::node_graph::shown_nodes;
use coollab_formats::ui_graph::ParticleHint;
use coollab_scenes::EntryLocation;
use slots::ColorsMixInAPickedSpace;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use utils::{Error, ErrorKind, session_hash};

/// Where the user fixes it, when the error knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    /// Those using what is wrong: the image file missing. The UiNodes themselves, a hidden one
    /// included, which whoever shows them shows as its outermost owner
    /// ([`shown_nodes`]).
    Nodes(Vec<NodeId>),
    ExportDialog,
    /// The few UiNodes that cost the preview the most, the costliest first: its links turn the
    /// performance badges on and show them, or halve the costliest's resolution.
    CostliestNodes(Vec<NodeId>),
    /// The preview a GPU crash paused: its link resumes it.
    PausedPreview,
}

/// An ongoing condition, one at a time per key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusKey {
    /// The graph does not compile.
    Compile,
    /// The graph compiles but does not render.
    Render,
    /// The graph renders, degraded: a pool past the slots the GPU indexes.
    /// Not drawn over the preview, which still shows what was asked.
    RenderWarning,
    /// Polling the GPU device for what it finished failed.
    GpuDevice,
    /// The GPU crashed rendering the preview, which renders nothing until resumed.
    GpuCrash,
    /// The audio device the project needs - the input, or the output playing its file - could not
    /// be opened, or stopped.
    AudioDevice,
    /// The project's audio file cannot be played: missing, of a format we don't decode.
    AudioFile,
    /// The MIDI ports cannot be heard: a system without MIDI, a port another app holds.
    MidiDevice,
    /// The controller mapping's last move could not drive its value.
    ControllerMapping(MappingId),
    /// A library file on disk does not parse, or loaded with warnings.
    LibraryFile(EntryLocation),
    /// A library file's path is not valid UTF-8, so it names no entry.
    MisnamedLibraryFile(PathBuf),
    /// The sidecar beside a library file does not parse.
    LibrarySidecar(EntryLocation),
    /// Some of the library folders cannot be watched.
    LibraryFolder,
    /// Two entries of one package share an id, which identifies neither.
    LibraryIds,
    /// A value set on one of the inputs of a UiNode, a placement or a layer no longer fits it.
    SlotValue(HolderId),
    /// The UiNode has no pins: its scene or its rule does not load, its rule does not compile in
    /// its particle scene's dimension, a pack's Inputs collide (`InterfaceState::Failed`).
    Interface(NodeId),
    /// The defaults of the inputs of the UiNode, or of the layer, cannot be placed: one places
    /// the UiNode's own scene, or sets an input its function has not
    /// (`ui_graph::plan_placements`).
    DefaultFunctions(HolderId),
    /// The UiNode's scene loaded or compiled degraded: an ISF of an unsupported
    /// version read as V2, a pass reading a buffer no pass wrote yet.
    SceneWarning(NodeId),
    /// What the rules of the particle scene shown leave to defaults that
    /// may hide a mistake.
    ParticleHint(ParticleHint),
    /// A file of the project is nowhere: one status per file, on every UiNode
    /// using it.
    MissingFile(AssetId),
    /// A file scenes came from cannot be read, so their updates are not
    /// offered: one status per file, on every UiNode running one of them.
    Origin(PathBuf),
    HttpServer,
    /// The window's surface gives no texture to draw the UI on.
    WindowSurface,
    /// The preview runs slowly, and the preview's own work is why: the
    /// project is heavy for this machine.
    SlowPreview,
}

/// An error as the sink keeps it.
#[derive(Clone, Debug)]
pub struct Report {
    pub id: u64,
    pub error: Error,
    pub location: Option<Location>,
}

impl Report {
    /// The UiNodes it points at; none for a report that points at no UiNode.
    pub fn nodes(&self) -> &[NodeId] {
        match &self.location {
            Some(Location::Nodes(nodes)) => nodes,
            // Slow is no fault of the UiNode's: no badge on it.
            Some(
                Location::ExportDialog | Location::CostliestNodes(_) | Location::PausedPreview,
            )
            | None => &[],
        }
    }
}

/// One line of the session's history.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub report: Report,
    /// For a status: its key, and whether it has since been cleared.
    pub status: Option<(StatusKey, bool)>,
}

/// How many history entries the Errors window keeps.
const HISTORY_KEPT: usize = 200;

/// Attached to a user error that has no fix to propose, deliberately: the
/// rare case, written where it is known.
#[derive(Debug)]
pub struct NoFixPossible;

#[derive(Default)]
pub struct Errors {
    statuses: Vec<(StatusKey, Report)>,
    /// The one-offs reported since `take_new_reports`, for the toasts.
    new_reports: Vec<Report>,
    history: VecDeque<HistoryEntry>,
    next_id: u64,
    /// Whether the Errors window is open.
    pub window_open: bool,
    /// Asked for a frame whenever what is shown changes: an error can
    /// arrive after this frame's toasts were drawn, or from a task while
    /// the app is idle, and would otherwise wait for the pointer to move.
    repaint: Option<egui::Context>,
    /// The library events already shown, by a hash of their target and
    /// message: a library repeating one every frame is shown once.
    library_events_seen: std::collections::HashSet<u64>,
    /// Every report since the test harness last took them, so a test fails
    /// on an error it did not expect.
    #[cfg(any(test, feature = "test-support"))]
    unclaimed: Vec<Report>,
}

impl Errors {
    /// From now on drawn in `ctx`'s frames. Before the editor exists the
    /// sink only records and logs.
    pub fn set_repaint(&mut self, ctx: &egui::Context) {
        self.repaint = Some(ctx.clone());
    }

    /// A one-off: shown as a toast until dismissed, logged once.
    pub fn report(&mut self, error: Error, location: Option<Location>) {
        let report = self.record(error, location, None);
        self.new_reports.push(report);
        self.request_repaint();
    }

    /// A warning or an error a library logged - already in the log, so not
    /// logged again. An error gets an entry in the history, never a toast or
    /// a count; with `toast`, the `log.toast_warnings` debug option, a
    /// warning and an error are both toasts. Each is shown once a session.
    /// Why so quietly: `204-Error Reporting.md`.
    pub fn library_event(
        &mut self,
        level: tracing::Level,
        target: &str,
        message: &str,
        toast: bool,
    ) {
        if level > tracing::Level::WARN
            || (level == tracing::Level::WARN && !toast)
            || !self
                .library_events_seen
                .insert(session_hash(&(target, message)))
        {
            return;
        }
        // Ours to look at: a library complaining is often a call of ours.
        let error = utils::internal_error!("{target} logged: {message}");
        let report = self.file(error, None, None);
        if toast {
            self.new_reports.push(report);
            self.request_repaint();
        }
    }

    /// The one-offs reported since the last call, for the toasts to show.
    pub fn take_new_reports(&mut self) -> Vec<Report> {
        std::mem::take(&mut self.new_reports)
    }

    fn request_repaint(&self) {
        if let Some(ctx) = &self.repaint {
            ctx.request_repaint();
        }
    }

    /// An ongoing condition, replacing the previous one under the same key.
    /// Logged when it starts and when it changes, not every frame it is
    /// re-set with the same error, nor when only the UiNodes it is on change.
    pub fn set_status(&mut self, key: StatusKey, error: Error, location: Option<Location>) {
        self.record_status(key, error, location);
    }

    /// [`Self::set_status`], also shown as a toast when it starts or changes: for a condition the
    /// user caused outside the editor, which they are looking at another window for.
    pub fn set_status_with_toast(
        &mut self,
        key: StatusKey,
        error: Error,
        location: Option<Location>,
    ) {
        if let Some(report) = self.record_status(key, error, location) {
            self.new_reports.push(report);
        }
    }

    /// [`Self::set_status`]; the report recorded, `None` when the status was already this error.
    fn record_status(
        &mut self,
        key: StatusKey,
        error: Error,
        location: Option<Location>,
    ) -> Option<Report> {
        if let Some((_, current)) = self
            .statuses
            .iter_mut()
            .find(|(current, _)| *current == key)
            && current.error.same_text(&error)
        {
            if current.location != location {
                current.location = location;
                self.request_repaint();
            }
            return None;
        }
        self.clear_status(&key);
        let report = self.record(error, location, Some(&key));
        self.statuses.push((key, report.clone()));
        self.request_repaint();
        Some(report)
    }

    /// Sets or clears a status from how its owner fared, which is how most
    /// owners report: the render either failed or it didn't.
    pub fn set_status_from(&mut self, key: StatusKey, result: Result<(), Error>) {
        match result {
            Ok(()) => self.clear_status(&key),
            Err(error) => self.set_status(key, error, None),
        }
    }

    /// Sets exactly `statuses` among those whose key `is_replaced` says: one
    /// it no longer lists is cleared, one unchanged is left as it is.
    pub fn replace_statuses(
        &mut self,
        is_replaced: impl Fn(&StatusKey) -> bool,
        statuses: impl IntoIterator<Item = (StatusKey, Error, Option<Location>)>,
    ) {
        let statuses: Vec<_> = statuses.into_iter().collect();
        let cleared: Vec<StatusKey> = self
            .statuses
            .iter()
            .map(|(key, _)| key)
            .filter(|key| is_replaced(key) && !statuses.iter().any(|(kept, _, _)| kept == *key))
            .cloned()
            .collect();
        for key in cleared {
            self.clear_status(&key);
        }
        for (key, error, location) in statuses {
            self.set_status(key, error, location);
        }
    }

    /// The cause is fixed: the status goes, and its history line says so.
    pub fn clear_status(&mut self, key: &StatusKey) {
        let Some(index) = self.statuses.iter().position(|(current, _)| current == key) else {
            return;
        };
        let (_, report) = self.statuses.remove(index);
        self.request_repaint();
        tracing::info!(target: "coollab::error", "cleared: {}", report.error.headline());
        if let Some(entry) = self
            .history
            .iter_mut()
            .rev()
            .find(|entry| entry.report.id == report.id)
            && let Some((_, cleared)) = &mut entry.status
        {
            *cleared = true;
        }
    }

    pub fn status(&self, key: &StatusKey) -> Option<&Report> {
        self.statuses
            .iter()
            .find(|(current, _)| current == key)
            .map(|(_, report)| report)
    }

    pub fn statuses(&self) -> impl Iterator<Item = (&StatusKey, &Report)> {
        self.statuses.iter().map(|(key, report)| (key, report))
    }

    pub fn history(&self) -> impl DoubleEndedIterator<Item = &HistoryEntry> {
        self.history.iter()
    }

    /// The UiNodes of `document` an active status points at, as the canvas shows them
    /// ([`shown_nodes`]), with what is wrong there.
    pub fn node_errors(&self, document: &Document) -> BTreeMap<NodeId, String> {
        self.statuses
            .iter()
            .flat_map(|(_, report)| {
                (shown_nodes(document, report.nodes()).into_iter())
                    .map(|node| (node, report.error.to_string()))
            })
            .collect()
    }

    /// Every report since the last call, for the test harness.
    #[cfg(any(test, feature = "test-support"))]
    pub fn take_unclaimed(&mut self) -> Vec<Report> {
        std::mem::take(&mut self.unclaimed)
    }

    /// Vets, numbers, logs and files the report; the caller shows it.
    fn record(
        &mut self,
        error: Error,
        location: Option<Location>,
        status: Option<&StatusKey>,
    ) -> Report {
        let report = self.file(error, location, status);
        // The level and the `[error]` tag already say it is an error; a
        // status names itself.
        let what = match status {
            Some(key) => format!("status {key:?}: "),
            None => String::new(),
        };
        let location_text = match &report.location {
            // Before the details, which run over several lines.
            Some(Location::Nodes(nodes)) => format!("at nodes {nodes:?}: "),
            Some(Location::ExportDialog) => "in the export dialog: ".to_owned(),
            Some(Location::PausedPreview) => "in the preview: ".to_owned(),
            Some(Location::CostliestNodes(nodes)) => format!("costliest nodes {nodes:?}: "),
            None => String::new(),
        };
        // Two macros rather than one `event!`: tracing needs the level at
        // the call site to build its static callsite.
        match report.error.kind() {
            ErrorKind::Internal => tracing::error!(
                target: "coollab::error",
                "{what}{location_text}{:?}", report.error
            ),
            ErrorKind::User | ErrorKind::Unsupported => tracing::warn!(
                target: "coollab::error",
                "{what}{location_text}{:?}", report.error
            ),
        }
        report
    }

    /// Vets, numbers and files the report in the history, without logging
    /// it.
    fn file(
        &mut self,
        error: Error,
        location: Option<Location>,
        status: Option<&StatusKey>,
    ) -> Report {
        self.next_id += 1;
        let report = Report {
            id: self.next_id,
            error: vet(with_coollab_fixes(error), location.as_ref(), status),
            location,
        };
        self.history.push_back(HistoryEntry {
            report: report.clone(),
            status: status.map(|key| (key.clone(), false)),
        });
        while self.history.len() > HISTORY_KEPT {
            self.history.pop_front();
        }
        #[cfg(any(test, feature = "test-support"))]
        self.unclaimed.push(report.clone());
        report
    }
}

/// `error`, with the fixes naming what Coollab offers that the packages raising it, which know
/// no product, cannot name.
fn with_coollab_fixes(error: Error) -> Error {
    if error.find::<ColorsMixInAPickedSpace>().is_some() {
        return error
            .fix("mix them with Mix Colors, which mixes them in the colour space it picks");
    }
    error
}

/// A user error must reach the user with something to do: a fix, or the
/// place to fix it - a UiNode, a dialog, or a status, which is shown where
/// its owner lives (`204-Error Reporting.md`). One with neither is a
/// mistake of ours: shown as such in a debug build, so it is noticed while
/// developing, and padded with a generic line in a release, where the user
/// still has to see the error.
fn vet(error: Error, location: Option<&Location>, status: Option<&StatusKey>) -> Error {
    match error.kind() {
        ErrorKind::Internal | ErrorKind::Unsupported => error,
        ErrorKind::User => {
            if !error.fixes().is_empty()
                || location.is_some()
                || status.is_some()
                || error.find::<NoFixPossible>().is_some()
                || utils::is_unsupported_in_browser(&error)
            {
                error
            } else if cfg!(debug_assertions) {
                error.internal_context(
                    "this user error proposes no fix - add one with `.fix(..)` where the cause is known",
                )
            } else {
                error.fix("if this keeps happening, report it from the Help menu")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::AuthoredIdMinter;
    use crate::document::test_support::place;
    use utils::{internal_error, user_error};

    #[test]
    fn a_status_is_logged_once_and_cleared_when_its_cause_is_fixed() {
        let mut errors = Errors::default();
        errors.set_status(StatusKey::Compile, user_error!("bad"), None);
        errors.set_status(StatusKey::Compile, user_error!("bad"), None);
        assert_eq!(errors.history().count(), 1);
        assert!(errors.status(&StatusKey::Compile).is_some());
        errors.set_status_from(StatusKey::Compile, Ok(()));
        assert!(errors.status(&StatusKey::Compile).is_none());
        assert_eq!(
            errors.history().next().unwrap().status,
            Some((StatusKey::Compile, true))
        );
    }

    #[test]
    fn a_user_error_without_a_fix_or_a_place_is_a_bug_of_ours() {
        let vetted = vet(user_error!("no fix"), None, None);
        assert_eq!(vetted.kind(), ErrorKind::Internal);
        let located = vet(user_error!("no fix"), Some(&Location::ExportDialog), None);
        assert_eq!(located.kind(), ErrorKind::User);
        let status = vet(user_error!("no fix"), None, Some(&StatusKey::Render));
        assert_eq!(status.kind(), ErrorKind::User);
        let fixed = vet(user_error!("no fix").fix("do this"), None, None);
        assert_eq!(fixed.kind(), ErrorKind::User);
        let deliberate = vet(user_error!("no fix").attach(NoFixPossible), None, None);
        assert_eq!(deliberate.kind(), ErrorKind::User);
        assert_eq!(
            vet(internal_error!("bug"), None, None).kind(),
            ErrorKind::Internal
        );
    }

    /// What a library logs is in the log already: an error gets a line in
    /// the history, once, and only the debug option makes toasts of them.
    #[test]
    fn a_library_s_error_is_in_the_history_once_and_a_toast_only_on_demand() {
        use tracing::Level;
        let mut errors = Errors::default();
        errors.library_event(Level::WARN, "wgpu", "a warning", false);
        errors.library_event(Level::ERROR, "wgpu", "an error", false);
        errors.library_event(Level::ERROR, "wgpu", "an error", false);
        assert_eq!(errors.history().count(), 1);
        assert!(errors.take_new_reports().is_empty());

        errors.library_event(Level::WARN, "winit", "a warning", true);
        assert_eq!(errors.take_new_reports().len(), 1);
    }

    #[test]
    fn node_errors_come_from_active_statuses_only() {
        let mut errors = Errors::default();
        let mut document = Document::new();
        let mut minter = AuthoredIdMinter::new().unwrap();
        let node = place(&mut document, &mut minter, "generator.fs");
        errors.report(user_error!("once"), Some(Location::Nodes(vec![node])));
        assert!(errors.node_errors(&document).is_empty());
        errors.set_status(
            StatusKey::Compile,
            user_error!("broken"),
            Some(Location::Nodes(vec![node])),
        );
        assert_eq!(errors.node_errors(&document).len(), 1);
        errors.clear_status(&StatusKey::Compile);
        assert!(errors.node_errors(&document).is_empty());
    }
}
