//! What a pull keeps from the call's last step, when nothing it depends on
//! moved since.

#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use super::{CallPull, PullScope, StoreAccess};
use crate::counters::Counter;
use crate::graph::loaded_executable::state::{CallPath, SimulationState};
use crate::prelude::*;

impl CallPull<'_> {
    /// The key each of the call's leaves has this pull: its external leaves,
    /// then the arguments it reads.
    pub(super) fn read_leaf_keys(&self, shared: &SharedContext<'_>) -> Result<Vec<Key>> {
        let context = self.key_context(shared);
        let external = self
            .function
            .leaves
            .iter()
            .map(|leaf| context.leaf_key(leaf));
        let arguments = self.function.parameters_read.iter().map(|&slot| {
            self.arguments
                .get(slot)
                .map(|argument| argument.key)
                .with_internal_context(|| format!("the call has no argument {slot}"))
        });
        external.chain(arguments).collect()
    }

    /// Takes the call's output from its memory when none of its leaves moved
    /// since a step that settled it: no op decided - its decisions are not
    /// even made room for - and the roots it wants asked for under the keys
    /// they were kept with, so the store keeps them fresh. `false` when the
    /// call must be decided (`244-Keys Kept Across Pulls.md`).
    pub(super) fn reuse_if_settled(
        &mut self,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> bool {
        if self.store_access == StoreAccess::WarmUp {
            return false;
        }
        // TODO(Runtime) a half settles nothing, so the callee of a call at a
        // rate of its own, and a function stepped as halves
        // (`FunctionAnalysis::steps_as_halves`), are decided - every op keyed
        // - every pull, even when nothing moved, and so is every caller of
        // one whose call is found: settle each half on its own if it ever
        // costs.
        if !self.is_whole() {
            return false;
        }
        if !self.memory.settled
            || !self.memory.settled_outputs.covers(self.wanted_outputs)
            || self.leaf_keys.is_none()
            || self.leaf_keys != self.memory.leaf_keys
        {
            return false;
        }
        let function = self.function;
        let masks = Arc::clone(&self.masks);
        let wanted = function
            .analysis
            .roots
            .iter()
            .copied()
            .filter(|root| masks.wanted_roots[root.0]);
        if wanted
            .clone()
            .any(|root| self.memory.root_outputs[root.0].is_none())
        {
            return false;
        }
        for root in wanted {
            let Some(key) = self.memory.root_outputs[root.0]
                .as_ref()
                .map(|kept| kept.key)
            else {
                continue;
            };
            if function.analysis.publishes[root.0] {
                let (published, asked_before) = self.look_up(key, state, shared);
                self.settle_root(root, key, published, asked_before, state, shared);
            }
        }
        self.reused = true;
        shared.store.counters().add(Counter::CallsReused, 1);
        true
    }

    /// Which of the call's leaves moved since its last step; `None` when it
    /// cannot tell, which is every one.
    pub(super) fn find_moved_leaves(&self) -> Option<Vec<bool>> {
        let (Some(now), Some(before)) = (&self.leaf_keys, &self.memory.leaf_keys) else {
            return None;
        };
        (now.len() == before.len()).then(|| {
            now.iter()
                .zip(before)
                .map(|(now, before)| now != before)
                .collect()
        })
    }

    /// The key `op` had in the last step, when none of its own leaves moved,
    /// it is not a job - whose status says more than its key - and each
    /// operand is current under the key it had then.
    pub(super) fn kept_key(&self, op: OpIndex, operation: &Operation) -> Option<Key> {
        let moved = self.moved_leaves.as_ref()?;
        let key = self.memory.keys_in_last_step[op.0]?;
        if operation.is_job()
            || self.function.direct_leaves[op.0]
                .iter()
                .any(|&leaf| moved[leaf])
        {
            return None;
        }
        // An operand standing in for a job, or calling a scene that did,
        // takes another key once the job is done, though nothing it reads
        // moved: its own leaves do not say it. And one standing in has no
        // key of its own to compare: two steps in a row, it may stand in
        // with two different jobs.
        let operands_kept = self.function.analysis.operands[op.0].iter().all(|operand| {
            is_same_known_key(
                self.ops[operand.0].status.current_key(),
                self.memory.keys_in_last_step[operand.0],
            )
        });
        operands_kept.then_some(key)
    }

    /// Remembers, as a step puts the call's memory back - made or only
    /// decided - the leaf keys it decided under, the key of each op current,
    /// and whether it settled, `calls` - the paths of the calls it decided
    /// and did not make, put back first - with it.
    pub(super) fn record_step(&mut self, state: &SimulationState, calls: &[CallPath]) {
        if self.store_access != StoreAccess::Step || self.reused || !self.is_whole() {
            return;
        }
        let settled = !self.settles_nothing
            && self.has_settled()
            && calls
                .iter()
                .all(|path| state.calls.get(path).is_some_and(|memory| memory.settled));
        let moved = self.memory.settled != settled
            || self.memory.settled_outputs != self.wanted_outputs
            || self.memory.leaf_keys != self.leaf_keys
            || self
                .ops
                .iter()
                .zip(&self.memory.keys_in_last_step)
                // Whether the keys it remembers would change, not whether an
                // op kept its key: one unknown in both steps changes nothing.
                .any(|(decision, kept)| decision.status.current_key() != *kept);
        if !moved {
            return;
        }
        let memory = Arc::make_mut(&mut self.memory);
        memory.settled = settled;
        memory.settled_outputs = self.wanted_outputs;
        memory.leaf_keys.clone_from(&self.leaf_keys);
        for (decision, kept) in self.ops.iter().zip(&mut memory.keys_in_last_step) {
            *kept = decision.status.current_key();
        }
    }

    /// It pulls the whole call as its store access does: not one of the
    /// halves of a call at a rate of its own - a step half, or its output
    /// in a step.
    fn is_whole(&self) -> bool {
        matches!(
            (self.scope, self.store_access),
            (PullScope::Step, StoreAccess::Step | StoreAccess::WarmUp)
                | (PullScope::Render, StoreAccess::Render)
        )
    }

    /// The next step under the same leaf keys would decide the same and run
    /// nothing: every op the step decided is current and started no job,
    /// and each root it wants is kept under its key, published when it may
    /// be. The calls it decided are checked by the caller (`record_step`).
    fn has_settled(&self) -> bool {
        let function = self.function;
        let analysis = &function.analysis;
        self.ops.iter().enumerate().all(|(index, decision)| {
            if !self.masks.decided[index] {
                return true;
            }
            let is_current =
                decision.status.current_key().is_some() && decision.job_to_start.is_none();
            let is_kept = !self.masks.wanted_roots[index]
                || (self.memory.root_outputs[index]
                    .as_ref()
                    .is_some_and(|outputs| Some(outputs.key) == decision.status.key())
                    && (!analysis.publishes[index] || decision.asked_before));
            is_current && is_kept
        })
    }
}

/// Two unknown keys are never the same: an op standing in may stand in with
/// another job each step.
fn is_same_known_key(now: Option<Key>, before: Option<Key>) -> bool {
    now.is_some() && now == before
}
