//! A call none of whose leaves moved since a step that settled it is not
//! decided again: its output comes from its memory (`244-Keys Kept Across
//! Pulls.md`).

#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use super::{CallPull, Need, OpStatus, StoreAccess};
use crate::audio::AudioCapture;
use crate::counters::Counter;
use crate::graph::keying::ExternalLeaf;
use crate::graph::loaded_module::state::SimulationState;
use crate::graph::pin_resolver::{render_size_key, variable_key};
use crate::prelude::*;

impl CallPull<'_> {
    /// The key of each leaf of the call this pull: its external leaves', then
    /// the arguments' it reads.
    pub(super) fn leaf_keys(
        &self,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> Result<Vec<Key>> {
        let external = self.function.leaves.iter().map(|leaf| match leaf {
            ExternalLeaf::Variable(id) => variable_key(shared.variables, id),
            ExternalLeaf::RenderSize => render_size_key(shared.render_size),
            ExternalLeaf::State => Ok(Key::of(&state.step_count)),
            ExternalLeaf::AudioCapture => {
                Ok(Key::of(&shared.audio_capture.map(AudioCapture::version)))
            }
            ExternalLeaf::UnhashedFiles => Ok(Key::of(&(state.instance, shared.files_root))),
        });
        let arguments = self.function.arguments_read.iter().map(|&slot| {
            self.arguments
                .get(slot)
                .map(|argument| argument.key)
                .with_internal_context(|| format!("the call has no argument {slot}"))
        });
        external.chain(arguments).collect()
    }

    /// Takes the call's output from its memory when its last step settled
    /// under this pull's leaf keys: no op decided, the roots it wants
    /// current under the keys they were kept with, and asked for, so the
    /// store keeps them fresh. `false` when the call must be decided.
    pub(super) fn reuse_settled(
        &mut self,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> bool {
        let is_step = match self.store_access {
            StoreAccess::Step => true,
            StoreAccess::Render => false,
            StoreAccess::WarmUp => return false,
        };
        if self.leaf_keys.is_none() || self.leaf_keys != self.memory.settled_under {
            return false;
        }
        let analysis = &self.function.analysis;
        let operations = &self.function.function.operations;
        let roots: Vec<(OpIndex, Key)> = {
            let wanted = (0..self.ops.len())
                .filter(|&index| analysis.is_root[index] && (is_step || !operations[index].is_sink()));
            let mut roots = Vec::new();
            for index in wanted {
                let Some(outputs) = &self.memory.root_outputs[index] else {
                    return false;
                };
                roots.push((OpIndex(index), outputs.key));
            }
            roots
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

    /// Remembers, as a step puts the call's memory back - made or only
    /// decided - the leaf keys it settled under, or that it did not settle:
    /// a failed or loading run never does.
    pub(super) fn record_settled(&mut self, state: &SimulationState) {
        if self.store_access != StoreAccess::Step || self.reused {
            return;
        }
        let settled = self
            .leaf_keys
            .clone()
            .filter(|_| !self.run_unsettled && self.has_settled(state));
        if self.memory.settled_under != settled {
            Arc::make_mut(&mut self.memory).settled_under = settled;
        }
    }

    /// The next step under the same leaf keys would decide the same and run
    /// nothing: every op the step decided is current and started no job,
    /// every call it decided settled too, and each root is kept under its
    /// key, published when it may be.
    pub(super) fn has_settled(&self, state: &SimulationState) -> bool {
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
            let calls_settled = decision
                .calls
                .calls
                .iter()
                .all(|call| call.has_settled(state));
            is_current && is_kept && calls_settled
        })
    }
}
