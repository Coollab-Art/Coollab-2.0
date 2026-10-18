//! The undo history: two stacks of edits, one entry per top-level command.
//!
//! An entry holds the *inverses* of what the command did, in the order undo
//! applies them. Applying them hands back the forward edits, which become the
//! redo entry - so one direction is stored and applying regenerates the
//! other. That is safe because every `Edit` is atomic and policy-free, which
//! makes `apply` a true involution. Two stacks rather than a list and a
//! cursor: a cursor points *between* entries, and "has anything been undone"
//! is then an off-by-one waiting to happen. See `177-Command and Edit.md`.

use super::{Coalesce, CoalesceKey};
use crate::document::{Document, Edit};
use utils::{Result, ResultExt};

#[derive(Default)]
pub struct History {
    /// Each entry: the edits that undo one command, in the order to apply them.
    done: Vec<Vec<Edit>>,
    /// Each entry: the edits that redo one undone command, in the order to
    /// apply them.
    undone: Vec<Vec<Edit>>,
    /// The inverses recorded so far for the command being executed, in the
    /// order they were applied.
    open: Option<Vec<Edit>>,
    /// The last committed entry that may still absorb a coalescing command:
    /// its key, when it was committed, and its gesture number. Cleared by
    /// anything that makes `done.last()` a different entry than it refers
    /// to - undo, redo, a command with another key - and by `EndEntry`.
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
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// The gesture the last command joined, while one is open: the same
    /// number for every command merged into one undo entry, a new one for
    /// the next entry. What the log groups a gesture's commands by, so its
    /// lines and the undo steps always agree.
    pub fn gesture(&self) -> Option<u64> {
        self.last_coalesce.as_ref().map(|gesture| gesture.number)
    }

    pub(super) fn begin_entry(&mut self) {
        self.open = Some(Vec::new());
    }

    /// Records the inverse of an edit a command just applied.
    pub(super) fn record(&mut self, inverse: Edit) {
        match &mut self.open {
            Some(open) => open.push(inverse),
            // An edit applied with no command running is a bug in the
            // caller, but losing its inverse would be worse: give it an
            // entry of its own.
            None => self.open = Some(vec![inverse]),
        }
    }

    /// Closes the entry being built. Empty entries are dropped - a command
    /// that changed nothing leaves nothing to undo - and a coalescing command
    /// merges into the previous entry when the key matches and, if there is an
    /// idle timeout, it has not elapsed.
    pub(super) fn commit_entry(&mut self, coalesce: Option<Coalesce>, now_in_seconds: f64) {
        let Some(mut inverses) = self.open.take() else {
            return;
        };
        if inverses.is_empty() {
            return;
        }
        // Undo applies them newest first.
        inverses.reverse();
        // New work invalidates whatever was undone.
        self.undone.clear();

        let merges_into = match (&coalesce, &self.last_coalesce) {
            (Some(coalesce), Some(last))
                if coalesce.key == last.key
                    && coalesce.idle_timeout.is_none_or(|timeout| {
                        now_in_seconds - last.committed_at < timeout.as_secs_f64()
                    }) =>
            {
                Some(last.number)
            }
            _ => None,
        };
        let number = match (merges_into, self.done.last_mut()) {
            (Some(number), Some(last)) => {
                merge_into(last, inverses);
                number
            }
            _ => {
                self.done.push(inverses);
                self.gestures_started += 1;
                self.gestures_started
            }
        };
        self.last_coalesce = coalesce.map(|coalesce| OpenGesture {
            key: coalesce.key,
            committed_at: now_in_seconds,
            number,
        });
    }

    /// Undoes what the entry being built has done so far and discards it -
    /// for a command that failed part-way, so it leaves the document as it
    /// found it.
    pub(super) fn rollback_entry(&mut self, document: &mut Document) -> Result<()> {
        let Some(inverses) = self.open.take() else {
            return Ok(());
        };
        for inverse in inverses.into_iter().rev() {
            inverse.apply(document)?;
        }
        Ok(())
    }

    pub(super) fn undo(&mut self, document: &mut Document) -> Result<()> {
        self.last_coalesce = None;
        let Some(entry) = self.done.pop() else {
            return Ok(());
        };
        let redo = apply_entry(entry, document)?;
        self.undone.push(redo);
        Ok(())
    }

    pub(super) fn redo(&mut self, document: &mut Document) -> Result<()> {
        self.last_coalesce = None;
        let Some(entry) = self.undone.pop() else {
            return Ok(());
        };
        let undo = apply_entry(entry, document)?;
        self.done.push(undo);
        Ok(())
    }

    /// The edit-done signal for one key. A no-op for any other key: a slider
    /// release arriving after an unrelated node move must not break *that*
    /// command's coalescing.
    pub(super) fn break_coalescing(&mut self, key: &CoalesceKey) {
        if self
            .last_coalesce
            .as_ref()
            .is_some_and(|last| last.key == *key)
        {
            self.last_coalesce = None;
        }
    }
}

/// Applies an entry and returns the entry that reverses it, in the order to
/// apply that one. An edit failing to apply is a bug in an inverse; the
/// entry is lost rather than half-kept.
fn apply_entry(entry: Vec<Edit>, document: &mut Document) -> Result<Vec<Edit>> {
    let mut reversed = Vec::with_capacity(entry.len());
    for edit in entry {
        reversed.push(
            edit.apply(document)
                .internal_context("an undo history entry could not be applied")?,
        );
    }
    reversed.reverse();
    Ok(reversed)
}

/// Folds a coalescing command's inverses into the entry before it. The new
/// inverses go first, since undo applies newest first - except one that sets
/// a property an older inverse already restores, which is dropped: undoing
/// a drag through A -> B -> C should land on A, and needs only "move back
/// to A" to do it. Sound because such edits are absolute (`Edit::overwrites`).
fn merge_into(entry: &mut Vec<Edit>, new_inverses: Vec<Edit>) {
    let mut merged: Vec<Edit> = new_inverses
        .into_iter()
        .filter(|new| !entry.iter().any(|old| old.overwrites(new)))
        .collect();
    merged.append(entry);
    *entry = merged;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::test_support::*;
    use crate::document::{NodeId, NodeIdMinter};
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

    /// Runs `edits` as one command's worth of work.
    fn command(
        history: &mut History,
        document: &mut Document,
        edits: Vec<Edit>,
        coalesce: Option<Coalesce>,
        now: f64,
    ) {
        history.begin_entry();
        for edit in edits {
            let inverse = edit.apply(document).unwrap();
            history.record(inverse);
        }
        history.commit_entry(coalesce, now);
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
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new();
        let a = place(&mut document, &mut minter, "generator.fs");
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
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 10.0)],
            None,
            0.0,
        );
        command(&mut history, &mut document, vec![], None, 1.0);

        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(a).unwrap().pos, Pos2::ZERO);
    }

    /// A drag reported every frame is one entry, and undoing it lands where
    /// the drag began - not one frame back.
    #[test]
    fn coalesced_moves_undo_in_one_step_to_the_start() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new();
        let a = place(&mut document, &mut minter, "generator.fs");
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
        assert_eq!(history.done.len(), 1);
        assert_eq!(
            history.done[0].len(),
            1,
            "one inverse per node, not per frame"
        );

        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(a).unwrap().pos, Pos2::ZERO);
        history.redo(&mut document).unwrap();
        assert_eq!(document.graph().node(a).unwrap().pos.x, 30.0);
    }

    #[test]
    fn a_different_key_or_a_structural_command_starts_a_new_entry() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "generator.fs");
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
        assert_eq!(history.done.len(), 2);

        let c = minter.mint();
        command(
            &mut history,
            &mut document,
            vec![Edit::AddNode {
                id: c,
                payload: classical("generator.fs", c),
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
            history.done.len(),
            4,
            "the add in between kept the two b-moves apart"
        );
    }

    #[test]
    fn end_entry_splits_a_gesture_from_the_next_one_with_the_same_key() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new();
        let a = place(&mut document, &mut minter, "generator.fs");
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
            history.done.len(),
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
        assert_eq!(history.done.len(), 2);
        // What the log groups by: one number per undo entry.
        assert!(first_gesture.is_some());
        assert_ne!(history.gesture(), first_gesture);
    }

    /// The timeout is checked when the next command arrives - there is no
    /// open entry to close, so nothing needs polling.
    #[test]
    fn a_command_after_the_idle_timeout_starts_a_new_entry() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new();
        let a = place(&mut document, &mut minter, "generator.fs");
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
        assert_eq!(history.done.len(), 1);
        command(
            &mut history,
            &mut document,
            vec![move_to(a, 30.0)],
            Some(coalesce),
            1.0,
        );
        assert_eq!(history.done.len(), 2);
    }

    /// Nudge, undo, nudge must not merge the second nudge into the entry the
    /// undo exposed.
    #[test]
    fn undo_breaks_coalescing() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new();
        let a = place(&mut document, &mut minter, "generator.fs");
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
        assert_eq!(history.done.len(), 1);
        history.undo(&mut document).unwrap();
        assert_eq!(document.graph().node(a).unwrap().pos, Pos2::ZERO);
    }

    /// A batch whose third edit fails leaves the document as it was.
    #[test]
    fn a_rolled_back_entry_leaves_the_document_untouched() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let before = positions(&document);

        history.begin_entry();
        for edit in [move_to(a, 10.0), move_to(a, 20.0)] {
            history.record(edit.apply(&mut document).unwrap());
        }
        // The third edit fails: a node that does not exist.
        assert!(
            Edit::MoveNode {
                id: minter.mint(),
                to: Pos2::ZERO,
            }
            .apply(&mut document)
            .is_err()
        );
        history.rollback_entry(&mut document).unwrap();

        assert_eq!(positions(&document), before);
        assert!(!history.can_undo());
    }
}
