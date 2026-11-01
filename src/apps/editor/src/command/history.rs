//! The undo history: Loro's `UndoManager` over the document, one entry per
//! top-level command, and the coalescing that merges a gesture's commands
//! into one entry. Undo reverts this session's own changes only, and keeps
//! the changes of other peers it would revert. See `177-Command and Edit.md`
//! and `209-Undo Scope and Drag Preview.md`.

use super::{Coalesce, CoalesceKey};
use crate::document::{Changes, Document};
use loro::{Frontiers, UndoManager};
use utils::{Result, ResultExt};

/// The origins of the commits undo must not record - a failed command taken
/// back, what undo keeps of others' changes - all starting with this.
const NOT_UNDOABLE: &str = "not-undoable";
const ROLLED_BACK: &str = "not-undoable:rolled-back";
/// A scene updated to the newer version of its origin by itself, because it
/// follows it.
pub const FOLLOWED_ORIGIN: &str = "not-undoable:followed-origin";
/// Who misses which linked file, and who copies it in: nobody asked for it.
pub const SHARED_FILES_ORIGIN: &str = "not-undoable:shared-files";
const KEPT_THROUGH_UNDO: &str = "not-undoable:kept-through-undo";

pub struct History {
    manager: UndoManager,
    /// The version before the command being executed.
    before_entry: Option<Frontiers>,
    /// The last committed entry that may still absorb a coalescing command:
    /// its key, when it was committed, and its gesture number. While it is
    /// set, the manager's group is open. Cleared by anything that makes the
    /// top of the stack a different entry than it refers to - undo, redo, a
    /// command with another key - and by `EndEntry`.
    last_coalesce: Option<OpenGesture>,
    /// Numbers each gesture entry, for [`History::gesture`].
    gestures_started: u64,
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
            manager,
            before_entry: None,
            last_coalesce: None,
            gestures_started: 0,
        }
    }

    pub fn can_undo(&self) -> bool {
        self.manager.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.manager.can_redo()
    }

    /// The gesture the last command joined, while one is open: the same
    /// number for every command merged into one undo entry, a new one for
    /// the next entry. What the log groups a gesture's commands by, so its
    /// lines and the undo steps always agree.
    pub fn gesture(&self) -> Option<u64> {
        self.last_coalesce.as_ref().map(|gesture| gesture.number)
    }

    pub(crate) fn begin_entry(&mut self, document: &Document) {
        self.before_entry = Some(document.loro().oplog_frontiers());
    }

    /// Commits the command's edits as one entry. A command that changed
    /// nothing leaves nothing to undo, and a coalescing command merges into
    /// the previous entry when the key matches and, if there is an idle
    /// timeout, it has not elapsed.
    pub(crate) fn commit_entry(
        &mut self,
        document: &Document,
        coalesce: Option<Coalesce>,
        now_in_seconds: f64,
    ) -> Result<()> {
        self.before_entry = None;
        if !document.has_uncommitted_edits() {
            return Ok(());
        }
        let number = match (&coalesce, &self.last_coalesce) {
            (Some(coalesce), Some(last))
                if coalesce.key == last.key
                    && coalesce.idle_timeout.is_none_or(|timeout| {
                        now_in_seconds - last.committed_at < timeout.as_secs_f64()
                    }) =>
            {
                last.number
            }
            _ => {
                // The edits are not committed yet, so a group started now
                // holds them.
                self.manager.group_end();
                if coalesce.is_some() {
                    self.manager
                        .group_start()
                        .internal_context("could not start an undo entry")?;
                }
                self.gestures_started += 1;
                self.gestures_started
            }
        };
        document.commit(None);
        self.last_coalesce = coalesce.map(|coalesce| OpenGesture {
            key: coalesce.key,
            committed_at: now_in_seconds,
            number,
        });
        Ok(())
    }

    /// Takes back what the entry being built has done so far, for a command
    /// that failed part-way, so it leaves the document as it found it.
    pub(crate) fn rollback_entry(&mut self, document: &mut Document) -> Result<()> {
        match self.before_entry.take() {
            Some(before) if document.has_uncommitted_edits() => {
                document.revert_to(&before, ROLLED_BACK)
            }
            _ => Ok(()),
        }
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
        self.manager.group_end();
        let before = document.loro().oplog_frontiers();
        step(&mut self.manager).internal_context("the undo history could not be applied")?;
        document.finish_undo(&before, KEPT_THROUGH_UNDO)
    }

    /// The edit-done signal for one key. A no-op for any other key: a slider
    /// release arriving after an unrelated node move must not break *that*
    /// command's coalescing.
    pub(crate) fn break_coalescing(&mut self, key: &CoalesceKey) {
        if self
            .last_coalesce
            .as_ref()
            .is_some_and(|last| last.key == *key)
        {
            self.last_coalesce = None;
            self.manager.group_end();
        }
    }

    /// Ends the gesture the last entry may still absorb: what another
    /// session's changes merged in do, so the next command makes an entry of
    /// its own.
    pub(crate) fn end_gesture(&mut self) {
        self.last_coalesce = None;
        self.manager.group_end();
    }

    /// How many entries undo can walk back.
    #[cfg(test)]
    fn entries(&self) -> usize {
        self.manager.undo_count()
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
        document.commit(None);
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
        history.begin_entry(document);
        for edit in edits {
            edit.apply(document).unwrap();
        }
        history.commit_entry(document, coalesce, now).unwrap();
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
        let authored = scene_authored(&mut document, "generator.fs");
        command(
            &mut history,
            &mut document,
            vec![Edit::AddNode {
                id: c,
                scene,
                authored,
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

        history.begin_entry(&document);
        for edit in [move_to(ids[0], 10.0), move_to(ids[0], 20.0)] {
            edit.apply(&mut document).unwrap();
        }
        // The third edit fails: a node that does not exist.
        assert!(move_to(minter.mint(), 0.0).apply(&mut document).is_err());
        history.rollback_entry(&mut document).unwrap();

        assert_eq!(positions(&document), before);
        assert!(!history.can_undo());
    }

    /// Undo reverts my own changes, never a teammate's newer one: Alice
    /// moves two nodes in one command, Bob then moves one of them, and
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
        bob.commit(None);
        alice.import(&[bob.export()]).unwrap();

        history.undo(&mut alice).unwrap();
        assert_eq!(alice.graph().node(a).unwrap().pos, Pos2::ZERO);
        assert_eq!(alice.graph().node(b).unwrap().pos.x, 99.0);
        history.redo(&mut alice).unwrap();
        assert_eq!(alice.graph().node(a).unwrap().pos.x, 10.0);
        assert_eq!(alice.graph().node(b).unwrap().pos.x, 99.0);
    }
}
