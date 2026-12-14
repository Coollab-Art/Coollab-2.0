//! The undo history: Loro's `UndoManager` over the document, one entry per
//! top-level command, and the coalescing that merges a gesture's commands
//! into one entry. Undo reverts this session's own changes only, and keeps
//! the changes of other peers it would revert. See `177-Command and Edit.md`
//! and `209-Undo Scope and Drag Preview.md`.

use super::{Coalesce, CoalesceKey};
use crate::document::{BeforeFirstCommit, Changes, Document, NOT_UNDOABLE};
use loro::{Frontiers, LoroError, UndoManager};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use utils::{Result, ResultExt, internal_error, lock};

/// The origins of the commits undo must not record - a failed command taken
/// back, what undo keeps of others' changes - all starting with
/// [`NOT_UNDOABLE`].
const ROLLED_BACK: &str = "not-undoable:rolled-back";
const KEPT_THROUGH_UNDO: &str = "not-undoable:kept-through-undo";

pub struct History {
    /// Shared with what opens an entry's undo group at its first commit
    /// (`begin_entry`).
    manager: Arc<Mutex<UndoManager>>,
    /// The command being executed, from `begin_entry` to its commit or
    /// rollback.
    entry: Option<OpenEntry>,
    /// The last committed entry that may still absorb a coalescing command:
    /// its key, when it was committed, and its gesture number. While it is
    /// set, the manager's group is open. Cleared by anything that makes the
    /// top of the stack a different entry than it refers to - undo, redo, a
    /// command with another key - and by `EndEntry`.
    last_coalesce: Option<OpenGesture>,
    /// Numbers each gesture entry, for [`History::gesture`].
    gestures_started: u64,
}

/// The last entry of the history, as [`History::last_entry`] stamps it: how
/// many entries undo can step back, and how many entries were ever made.
/// Undoing an entry and making another restores the first count, never the
/// second.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Deserialize, JsonSchema)]
pub struct EntryStamp {
    undo_count: usize,
    entries_made: u64,
}

impl EntryStamp {
    /// Whether the entry `self` stamped is still the last one, or was undone
    /// since, or something else was done since, as of `now`.
    pub fn compare_with(self, now: Self) -> StampedEntry {
        if self == now {
            StampedEntry::Last
        } else if self.entries_made == now.entries_made && now.undo_count < self.undo_count {
            StampedEntry::Undone
        } else {
            StampedEntry::Buried
        }
    }
}

/// Where a stamped entry stands now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StampedEntry {
    Last,
    Undone,
    /// Another entry was made since.
    Buried,
}

struct OpenEntry {
    /// The version before the command.
    before: Frontiers,
    coalesce: Option<Coalesce>,
    now_in_seconds: f64,
    /// Where the command's first commit put it in the undo history: `None`
    /// while none of its edits committed. Set from the document, by the hook
    /// `begin_entry` gives it.
    first_commit: Arc<Mutex<Option<FirstCommit>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstCommit {
    /// It opened an undo entry of its own.
    OpenedEntry,
    /// It merged into the gesture's entry, still open.
    JoinedGesture,
}

struct OpenGesture {
    key: CoalesceKey,
    committed_at: f64,
    number: u64,
}

impl History {
    /// Undoes what `document` records from now on.
    pub fn new(document: &Document) -> Self {
        let mut manager = UndoManager::new(document.loro());
        manager.add_exclude_origin_prefix(NOT_UNDOABLE);
        // Loro keeps 100 by default; the history had no limit.
        manager.set_max_undo_steps(usize::MAX);
        Self {
            manager: Arc::new(Mutex::new(manager)),
            entry: None,
            last_coalesce: None,
            gestures_started: 0,
        }
    }

    pub fn can_undo(&self) -> bool {
        lock(&self.manager).can_undo()
    }

    pub fn can_redo(&self) -> bool {
        lock(&self.manager).can_redo()
    }

    /// What identifies the last entry, the one the command running opened
    /// included: equal to an earlier stamp while that entry is the last one
    /// again, after an undo and a redo too.
    pub fn last_entry(&self) -> EntryStamp {
        let opened_now = self
            .entry
            .as_ref()
            .is_some_and(|entry| *lock(&entry.first_commit) == Some(FirstCommit::OpenedEntry));
        EntryStamp {
            undo_count: lock(&self.manager).undo_count(),
            entries_made: self.gestures_started + u64::from(opened_now),
        }
    }

    /// The gesture the last command joined, while one is open: the same
    /// number for every command merged into one undo entry, a new one for
    /// the next entry. What the log groups a gesture's commands by, so its
    /// lines and the undo steps always agree.
    pub fn gesture(&self) -> Option<u64> {
        self.last_coalesce.as_ref().map(|gesture| gesture.number)
    }

    /// Opens the entry of a command about to run: each of its edits commits,
    /// and all of them fall in one undo entry - a new one, or the gesture
    /// still open when `coalesce` continues it (same key, within its idle
    /// timeout). The undo group opens right before the first commit, so a
    /// command that changes nothing leaves no entry, and keeps a gesture
    /// open: Loro's group holds what is committed while it is open.
    pub(crate) fn begin_entry(
        &mut self,
        document: &mut Document,
        coalesce: Option<Coalesce>,
        now_in_seconds: f64,
    ) -> Result<()> {
        // A checkout (comparing versions, `conflicts_since`) leaves the
        // manager unable to open a group, or to record the next commit, until
        // it marks where the history stands: here, nothing is pending.
        lock(&self.manager)
            .record_new_checkpoint()
            .internal_context("could not mark the start of an undo entry")?;
        let joins_gesture = match (&coalesce, &self.last_coalesce) {
            (Some(coalesce), Some(last)) => {
                coalesce.key == last.key
                    && coalesce.idle_timeout.is_none_or(|timeout| {
                        now_in_seconds - last.committed_at < timeout.as_secs_f64()
                    })
            }
            _ => false,
        };
        let first_commit = Arc::new(Mutex::new(None));
        let hook: BeforeFirstCommit = {
            let manager = self.manager.clone();
            let first_commit = first_commit.clone();
            Box::new(move || {
                let mut manager = lock(&manager);
                let placed = if joins_gesture {
                    // Loro closes the group itself when an import overlaps
                    // it: the command then opens an entry of its own.
                    match manager.group_start() {
                        Err(LoroError::UndoGroupAlreadyStarted) => FirstCommit::JoinedGesture,
                        started => {
                            started.internal_context("could not start an undo entry")?;
                            FirstCommit::OpenedEntry
                        }
                    }
                } else {
                    manager.group_end();
                    manager
                        .group_start()
                        .internal_context("could not start an undo entry")?;
                    FirstCommit::OpenedEntry
                };
                *lock(&first_commit) = Some(placed);
                Ok(())
            })
        };
        document.set_before_first_commit(Some(hook));
        self.entry = Some(OpenEntry {
            before: document.loro().oplog_frontiers(),
            coalesce,
            now_in_seconds,
            first_commit,
        });
        Ok(())
    }

    /// Ends the command's entry: a command none of whose edits committed
    /// leaves nothing to undo; one that did closes its undo entry, unless it
    /// coalesces, which leaves it open for the next command of its gesture.
    pub(crate) fn commit_entry(&mut self, document: &mut Document) -> Result<()> {
        document.set_before_first_commit(None);
        let Some(entry) = self.entry.take() else {
            return Ok(());
        };
        let Some(first_commit) = *lock(&entry.first_commit) else {
            return Ok(());
        };
        let number = if first_commit == FirstCommit::JoinedGesture
            && let Some(last) = &self.last_coalesce
        {
            last.number
        } else {
            self.gestures_started += 1;
            self.gestures_started
        };
        match entry.coalesce {
            Some(coalesce) => {
                self.last_coalesce = Some(OpenGesture {
                    key: coalesce.key,
                    committed_at: entry.now_in_seconds,
                    number,
                });
            }
            None => {
                self.last_coalesce = None;
                lock(&self.manager).group_end();
            }
        }
        Ok(())
    }

    /// Takes back what the entry's edits have done so far, for a command
    /// that failed part-way, so it leaves the document as it found it - and
    /// no undo entry: one it opened, now empty in effect, would cost an undo
    /// that does nothing, so it is consumed. What else the command committed,
    /// an undo, stays. The redo stack does not come back: the edits that
    /// committed cleared it.
    pub(crate) fn rollback_entry(&mut self, document: &mut Document) -> Result<()> {
        document.set_before_first_commit(None);
        let Some(entry) = self.entry.take() else {
            return Ok(());
        };
        let first_commit = *lock(&entry.first_commit);
        // An edit that failed, or whose first commit did, left its writes
        // uncommitted.
        if first_commit.is_none() && !document.has_uncommitted_writes() {
            return Ok(());
        }
        let opened_entry = first_commit == Some(FirstCommit::OpenedEntry);
        if opened_entry {
            self.last_coalesce = None;
            lock(&self.manager).group_end();
        }
        document.revert_to(&entry.before, ROLLED_BACK)?;
        if opened_entry {
            // The undo that consumes the entry, a no-op once reverted, still
            // commits ops (setting what is already there) and pushes a redo
            // item, a no-op too: consumed in turn, it pushes nothing. The
            // edits that committed had emptied the redo stack, so that item
            // is the only one.
            let mut manager = lock(&self.manager);
            manager
                .undo()
                .internal_context("could not drop the undo entry of a command that failed")?;
            let redid = manager
                .redo()
                .internal_context("could not drop the undo entry of a command that failed")?;
            drop(manager);
            document.project_touched()?;
            if redid {
                return Err(internal_error!(
                    "dropping the undo entry of a command that failed left a redo that does something"
                ));
            }
        }
        Ok(())
    }

    /// Returns what the undo changed, to show the user.
    pub(crate) fn undo(&mut self, document: &mut Document) -> Result<Changes> {
        self.step(document, UndoManager::undo)
    }

    pub(crate) fn redo(&mut self, document: &mut Document) -> Result<Changes> {
        self.step(document, UndoManager::redo)
    }

    fn step(
        &mut self,
        document: &mut Document,
        step: fn(&mut UndoManager) -> loro::LoroResult<bool>,
    ) -> Result<Changes> {
        self.last_coalesce = None;
        // A fork, not `fork_at` after the step: Loro refuses `fork_at` on a
        // shallow document, which a bug report's project opens as.
        let before = document.loro().fork();
        {
            let mut manager = lock(&self.manager);
            manager.group_end();
            step(&mut manager).internal_context("the undo history could not be applied")?;
        }
        document.finish_undo(&before, KEPT_THROUGH_UNDO)
    }

    /// The edit-done signal for one key. A no-op for any other key: a slider
    /// release arriving after an unrelated UiNode move must not break *that*
    /// command's coalescing.
    pub(crate) fn break_coalescing(&mut self, key: &CoalesceKey) {
        if self
            .last_coalesce
            .as_ref()
            .is_some_and(|last| last.key == *key)
        {
            self.last_coalesce = None;
            lock(&self.manager).group_end();
        }
    }

    /// Ends the gesture the last entry may still absorb: what another
    /// session's changes merged in do, so the next command makes an entry of
    /// its own.
    pub(crate) fn end_gesture(&mut self) {
        self.last_coalesce = None;
        lock(&self.manager).group_end();
    }

    /// How many entries undo can walk back.
    #[cfg(test)]
    fn entries(&self) -> usize {
        lock(&self.manager).undo_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::test_support::*;
    use crate::document::{Edit, NodeId, NodeIdMinter};
    use egui::Pos2;
    use std::collections::BTreeSet;
    use std::time::Duration;

    fn positions(document: &Document) -> Vec<(NodeId, Pos2)> {
        document
            .graph()
            .nodes()
            .map(|(id, node)| (id, node.pos))
            .collect()
    }

    /// A document holding `count` generators, placed before the history
    /// starts so undo can't walk past them.
    fn fixture(count: usize) -> (Document, History, NodeIdMinter, Vec<NodeId>) {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let ids = (0..count)
            .map(|_| place(&mut document, &mut minter, "generator.fs"))
            .collect();
        let history = History::new(&document);
        (document, history, minter, ids)
    }

    /// Runs `edits` as one command's worth of work.
    fn command(
        history: &mut History,
        document: &mut Document,
        edits: Vec<Edit>,
        coalesce: Option<Coalesce>,
        now: f64,
    ) {
        history.begin_entry(document, coalesce, now).unwrap();
        for edit in edits {
            edit.apply(document).unwrap();
        }
        history.commit_entry(document).unwrap();
    }

    fn move_to(id: NodeId, x: f32) -> Edit {
        Edit::MoveNode {
            id,
            to: Pos2::new(x, 0.0),
        }
    }

    fn positions_key(ids: &[NodeId]) -> Coalesce {
        Coalesce {
            key: CoalesceKey::NodePositions(ids.iter().copied().collect::<BTreeSet<_>>()),
            idle_timeout: None,
        }
    }

    #[test]
    fn undo_and_redo_walk_the_entries_both_ways() {
        let (mut document, mut history, _, ids) = fixture(1);
        let a = ids[0];
        let empty = positions(&document);
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 10.0)],
            None,
            0.0,
        );
        let after_first = positions(&document);
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 20.0)],
            None,
            1.0,
        );
        let after_second = positions(&document);

        history.undo(&mut document).unwrap();
        assert_eq!(positions(&document), after_first);
        history.undo(&mut document).unwrap();
        assert_eq!(positions(&document), empty);
        assert!(!history.can_undo());
        history.redo(&mut document).unwrap();
        history.redo(&mut document).unwrap();
        assert_eq!(positions(&document), after_second);
        assert!(!history.can_redo());
    }

    /// A command that changed nothing must not cost the user a Ctrl+Z.
    #[test]
    fn a_command_with_no_edits_records_no_entry() {
        let (mut document, mut history, _, ids) = fixture(1);
        command(
            &mut history,
            &mut document,
            vec![move_to(ids[0], 10.0)],
            None,
            0.0,
        );
        command(&mut history, &mut document, vec![], None, 1.0);

        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(ids[0]).unwrap().pos, Pos2::ZERO);
    }

    /// Arrow-key nudges are one entry, and undoing them lands where they
    /// began - not one nudge back.
    #[test]
    fn coalesced_moves_undo_in_one_step_to_the_start() {
        let (mut document, mut history, _, ids) = fixture(1);
        let a = ids[0];
        let key = positions_key(&[a]);
        for (frame, x) in [10.0, 20.0, 30.0].into_iter().enumerate() {
            command(
                &mut history,
                &mut document,
                vec![move_to(a, x)],
                Some(key.clone()),
                frame as f64,
            );
        }
        assert_eq!(history.entries(), 1);

        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(a).unwrap().pos, Pos2::ZERO);
        history.redo(&mut document).unwrap();
        assert_eq!(document.graph().node(a).unwrap().pos.x, 30.0);
    }

    #[test]
    fn a_different_key_or_a_structural_command_starts_a_new_entry() {
        let (mut document, mut history, mut minter, ids) = fixture(2);
        let (a, b) = (ids[0], ids[1]);
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 10.0)],
            Some(positions_key(&[a])),
            0.0,
        );
        command(
            &mut history,
            &mut document,
            vec![move_to(b, 10.0)],
            Some(positions_key(&[b])),
            1.0,
        );
        assert_eq!(history.entries(), 2);

        let c = minter.mint();
        let scene = scene(&mut document);
        let kind = scene_kind(&mut document, "generator.fs");
        command(
            &mut history,
            &mut document,
            vec![Edit::AddNode {
                id: c,
                scene,
                kind,
                pos: Pos2::ZERO,
            }],
            None,
            2.0,
        );
        command(
            &mut history,
            &mut document,
            vec![move_to(b, 20.0)],
            Some(positions_key(&[b])),
            3.0,
        );
        assert_eq!(
            history.entries(),
            4,
            "the add in between kept the two b-moves apart"
        );
    }

    #[test]
    fn end_entry_splits_a_gesture_from_the_next_one_with_the_same_key() {
        let (mut document, mut history, mut minter, ids) = fixture(1);
        let a = ids[0];
        let key = positions_key(&[a]);
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 10.0)],
            Some(key.clone()),
            0.0,
        );
        history.break_coalescing(&CoalesceKey::NodePositions([minter.mint()].into()));
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 20.0)],
            Some(key.clone()),
            1.0,
        );
        assert_eq!(
            history.entries(),
            1,
            "a break for another key changes nothing"
        );

        let first_gesture = history.gesture();
        history.break_coalescing(&key.key);
        assert_eq!(history.gesture(), None, "the gesture is over");
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 30.0)],
            Some(key),
            2.0,
        );
        assert_eq!(history.entries(), 2);
        // What the log groups by: one number per undo entry.
        assert!(first_gesture.is_some());
        assert_ne!(history.gesture(), first_gesture);
    }

    /// The timeout is checked when the next command arrives - there is no
    /// open entry to close, so nothing needs polling.
    #[test]
    fn a_command_after_the_idle_timeout_starts_a_new_entry() {
        let (mut document, mut history, _, ids) = fixture(1);
        let a = ids[0];
        let coalesce = Coalesce {
            idle_timeout: Some(Duration::from_millis(500)),
            ..positions_key(&[a])
        };
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 10.0)],
            Some(coalesce.clone()),
            0.0,
        );
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 20.0)],
            Some(coalesce.clone()),
            0.2,
        );
        assert_eq!(history.entries(), 1);
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 30.0)],
            Some(coalesce),
            1.0,
        );
        assert_eq!(history.entries(), 2);
    }

    /// Nudge, undo, nudge must not merge the second nudge into the entry the
    /// undo exposed.
    #[test]
    fn undo_breaks_coalescing() {
        let (mut document, mut history, _, ids) = fixture(1);
        let a = ids[0];
        let key = positions_key(&[a]);
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 10.0)],
            Some(key.clone()),
            0.0,
        );
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 20.0)],
            Some(key.clone()),
            1.0,
        );
        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(a).unwrap().pos, Pos2::ZERO);

        command(
            &mut history,
            &mut document,
            vec![move_to(a, 5.0)],
            Some(key),
            2.0,
        );
        assert_eq!(history.entries(), 1);
        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(a).unwrap().pos, Pos2::ZERO);
    }

    /// A batch whose third edit fails leaves the document as it was.
    #[test]
    fn a_rolled_back_entry_leaves_the_document_untouched() {
        let (mut document, mut history, mut minter, ids) = fixture(1);
        let before = positions(&document);

        history.begin_entry(&mut document, None, 0.0).unwrap();
        for edit in [move_to(ids[0], 10.0), move_to(ids[0], 20.0)] {
            edit.apply(&mut document).unwrap();
        }
        // The third edit fails: a UiNode that does not exist.
        assert!(move_to(minter.mint(), 0.0).apply(&mut document).is_err());
        history.rollback_entry(&mut document).unwrap();

        assert_eq!(positions(&document), before);
        assert!(!history.can_undo());
    }

    /// A command that failed part-way leaves no undo entry, not even one
    /// that would do nothing: the next undo takes back the command before
    /// it. Each edit commits, so the failed one's edits were in the history.
    #[test]
    fn a_rolled_back_entry_costs_no_undo() {
        let (mut document, mut history, mut minter, ids) = fixture(1);
        command(
            &mut history,
            &mut document,
            vec![move_to(ids[0], 5.0)],
            None,
            0.0,
        );

        history.begin_entry(&mut document, None, 0.0).unwrap();
        move_to(ids[0], 10.0).apply(&mut document).unwrap();
        assert!(move_to(minter.mint(), 0.0).apply(&mut document).is_err());
        history.rollback_entry(&mut document).unwrap();

        assert_eq!(history.entries(), 1);
        assert!(!history.can_redo(), "dropping the entry leaves no redo");
        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(ids[0]).unwrap().pos, Pos2::ZERO);
    }

    /// A command that undoes, then fails, keeps the undo: only its own edits
    /// are taken back, never the entry before it.
    #[test]
    fn a_failed_command_keeps_the_undo_it_ran() {
        let (mut document, mut history, mut minter, ids) = fixture(1);
        command(
            &mut history,
            &mut document,
            vec![move_to(ids[0], 5.0)],
            None,
            0.0,
        );

        history.begin_entry(&mut document, None, 0.0).unwrap();
        history.undo(&mut document).unwrap();
        assert!(move_to(minter.mint(), 0.0).apply(&mut document).is_err());
        history.rollback_entry(&mut document).unwrap();

        assert_eq!(document.graph().node(ids[0]).unwrap().pos, Pos2::ZERO);
        assert!(history.can_redo());
        assert!(!history.can_undo());
    }

    /// An edit whose first commit fails leaves its writes uncommitted: the
    /// rollback takes them back, so no later commit records them as an undo
    /// entry of their own.
    #[test]
    fn writes_left_by_a_failed_first_commit_are_taken_back() {
        let (mut document, mut history, _, ids) = fixture(1);
        history.begin_entry(&mut document, None, 0.0).unwrap();
        document.set_before_first_commit(Some(Box::new(|| Err(internal_error!("no group")))));
        assert!(move_to(ids[0], 10.0).apply(&mut document).is_err());
        history.rollback_entry(&mut document).unwrap();
        assert_eq!(document.graph().node(ids[0]).unwrap().pos, Pos2::ZERO);

        command(
            &mut history,
            &mut document,
            vec![move_to(ids[0], 20.0)],
            None,
            1.0,
        );
        assert_eq!(history.entries(), 1);
        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(ids[0]).unwrap().pos, Pos2::ZERO);
    }

    /// A teammate's change to what my gesture holds closes Loro's group: the
    /// next command of the gesture is then one entry of its own, not one per
    /// edit.
    #[test]
    fn a_command_joining_a_gesture_loro_closed_is_one_entry() {
        let (mut alice, mut history, _, ids) = fixture(2);
        let (a, b) = (ids[0], ids[1]);
        let key = positions_key(&[a, b]);
        command(
            &mut history,
            &mut alice,
            vec![move_to(a, 10.0), move_to(b, 10.0)],
            Some(key.clone()),
            0.0,
        );

        let mut bob = Document::new();
        bob.import(&[alice.export()]).unwrap();
        move_to(a, 99.0).apply(&mut bob).unwrap();
        alice.import(&[bob.export()]).unwrap();

        command(
            &mut history,
            &mut alice,
            vec![move_to(a, 20.0), move_to(b, 20.0)],
            Some(key),
            1.0,
        );
        assert_eq!(history.entries(), 2);
    }

    /// Undo reverts my own changes, never a teammate's newer one: Alice
    /// moves two UiNodes in one command, Bob then moves one of them, and
    /// Alice's undo puts back only the other.
    #[test]
    fn undo_keeps_a_teammates_later_change() {
        let (mut alice, mut history, _, ids) = fixture(2);
        let (a, b) = (ids[0], ids[1]);
        command(
            &mut history,
            &mut alice,
            vec![move_to(a, 10.0), move_to(b, 10.0)],
            None,
            0.0,
        );

        let mut bob = Document::new();
        bob.import(&[alice.export()]).unwrap();
        Edit::MoveNode {
            id: b,
            to: Pos2::new(99.0, 0.0),
        }
        .apply(&mut bob)
        .unwrap();
        alice.import(&[bob.export()]).unwrap();

        history.undo(&mut alice).unwrap();
        assert_eq!(alice.graph().node(a).unwrap().pos, Pos2::ZERO);
        assert_eq!(alice.graph().node(b).unwrap().pos.x, 99.0);
        history.redo(&mut alice).unwrap();
        assert_eq!(alice.graph().node(a).unwrap().pos.x, 10.0);
        assert_eq!(alice.graph().node(b).unwrap().pos.x, 99.0);
    }
}
