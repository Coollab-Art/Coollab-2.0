//! What a pull keeps from the call's last step, when nothing it depends on
//! moved since.

#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use super::{CallPull, Need, OpStatus, StoreAccess};
use crate::counters::Counter;
use crate::graph::loaded_module::state::{CallPath, SimulationState};
use crate::prelude::*;

impl CallPull<'_> {
    /// The key each of the call's leaves has this pull: its external leaves,
    /// then the arguments it reads.
    pub(super) fn read_leaf_keys(
        &self,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> Result<Vec<Key>> {
        let context = self.key_context(state, shared);
        let external = self
            .function
            .leaves
            .iter()
            .map(|leaf| context.leaf_key(leaf));
        let arguments = self.function.arguments_read.iter().map(|&slot| {
            self.arguments
                .get(slot)
                .map(|argument| argument.key)
                .with_internal_context(|| format!("the call has no argument {slot}"))
        });
        external.chain(arguments).collect()
    }

    /// Takes the call's output from its memory when none of its leaves moved
    /// since a step that settled it: no op decided, the roots it wants
    /// current under the keys they were kept with, and asked for, so the
    /// store keeps them fresh. `false` when the call must be decided
    /// (`244-Keys Kept Across Pulls.md`).
    pub(super) fn reuse_if_settled(
        &mut self,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> bool {
        let is_step = match self.store_access {
            StoreAccess::Step => true,
            StoreAccess::Render => false,
            StoreAccess::WarmUp => return false,
        };
        if !self.memory.settled
            || self.leaf_keys.is_none()
            || self.leaf_keys != self.memory.leaf_keys
        {
            return false;
        }
        let Some(roots) = self.kept_roots(is_step) else {
            return false;
        };
        for (root, key) in roots {
            self.ops[root.0].status = OpStatus::Current(key);
            self.ops[root.0].need = Need::Needed;
            self.ask_the_store(root, state, shared);
        }
        self.reused = true;
        shared.store.counters().add(Counter::CallsReused, 1);
        true
    }

    /// The roots a pull of the call wants - a step's sinks too - each with
    /// the key its kept output has; `None` when one kept none.
    fn kept_roots(&self, is_step: bool) -> Option<Vec<(OpIndex, Key)>> {
        let analysis = &self.function.analysis;
        let operations = &self.function.function.operations;
        (0..self.ops.len())
            .filter(|&index| analysis.is_root[index] && (is_step || !operations[index].is_sink()))
            .map(|index| {
                let outputs = self.memory.root_outputs[index].as_ref()?;
                Some((OpIndex(index), outputs.key))
            })
            .collect()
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
        // An operand standing in for a job, or calling a scene that did,
        // takes another key once the job is done, though nothing it reads
        // moved: its own leaves do not say it.
        let operands_kept = self.function.analysis.operands[op.0].iter().all(|operand| {
            matches!(
                self.ops[operand.0].status,
                OpStatus::Current(now) if Some(now) == self.memory.keys_in_last_step[operand.0]
            )
        });
        let still = !operation.is_job()
            && !self.function.direct_leaves[op.0]
                .iter()
                .any(|&leaf| moved[leaf])
            && operands_kept;
        still.then_some(key)
    }

    /// Remembers, as a step puts the call's memory back - made or only
    /// decided - the leaf keys it decided under, the key of each op current,
    /// and whether it settled, `calls` - the paths of the calls it decided
    /// and did not make, put back first - with it.
    pub(super) fn record_step(&mut self, state: &SimulationState, calls: &[CallPath]) {
        if self.store_access != StoreAccess::Step || self.reused {
            return;
        }
        let settled = !self.settles_nothing
            && self.has_settled()
            && calls
                .iter()
                .all(|path| state.calls.get(path).is_some_and(|memory| memory.settled));
        let current_key = |status: &OpStatus| match status {
            OpStatus::Current(key) => Some(*key),
            OpStatus::Unkeyed
            | OpStatus::Previous(_)
            | OpStatus::Placeholder(_)
            | OpStatus::Pending
            | OpStatus::Failed(_) => None,
        };
        let moved = self.memory.settled != settled
            || self.memory.leaf_keys != self.leaf_keys
            || self
                .ops
                .iter()
                .zip(&self.memory.keys_in_last_step)
                .any(|(decision, kept)| current_key(&decision.status) != *kept);
        if !moved {
            return;
        }
        let memory = Arc::make_mut(&mut self.memory);
        memory.settled = settled;
        memory.leaf_keys.clone_from(&self.leaf_keys);
        for (decision, kept) in self.ops.iter().zip(&mut memory.keys_in_last_step) {
            *kept = current_key(&decision.status);
        }
    }

    /// The next step under the same leaf keys would decide the same and run
    /// nothing: every op the step decided is current and started no job,
    /// and each root is kept under its key, published when it may be. The
    /// calls it decided are checked by the caller (`record_step`).
    fn has_settled(&self) -> bool {
        let analysis = &self.function.analysis;
        self.ops.iter().enumerate().all(|(index, decision)| {
            if !analysis.reachable_in_step[index] {
                return true;
            }
            let is_current =
                matches!(decision.status, OpStatus::Current(_)) && decision.job_to_start.is_none();
            let is_kept = !analysis.is_root[index]
                || (self.memory.root_outputs[index]
                    .as_ref()
                    .is_some_and(|outputs| Some(outputs.key) == decision.status.key())
                    && (!analysis.publishes[index] || decision.asked_before));
            is_current && is_kept
        })
    }
}
