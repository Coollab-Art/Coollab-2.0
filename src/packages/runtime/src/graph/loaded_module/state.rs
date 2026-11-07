use crate::operations::SwitcherState;
use crate::prelude::*;
use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};

/// Where a call is, from the entry function: a hash chain of the call sites
/// that led to it. What a call's state is kept under, so the same function
/// called from two places keeps two states.
// TODO(Runtime) A call site is its op's index and a slot in the op, which a
// recompile may move: state carried over across recompiles needs the
// authored node's id instead (`222-Flat Module.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallPath(Key);

impl CallPath {
    pub(crate) fn entry() -> Self {
        Self(Key::of(&"entry"))
    }

    /// The path of the `slot`-th call `op` makes (a switcher's scene, a
    /// per-channel body's channel).
    pub(crate) fn child(self, op: OpIndex, slot: usize) -> Self {
        Self(Key::of(&(self.0, op.0, slot)))
    }
}

/// What a simulation keeps between pulls: per call, its roots' last outputs
/// and keys; its frame-history rings; its switchers' selection; what its ops
/// keep between frames.
#[derive(Debug)]
pub(crate) struct SimulationState {
    /// This simulation among all the runtime's: what a file read with no
    /// content hash keys itself on (`KeyKind::UnhashedFile`).
    pub instance: u64,
    pub(super) calls: HashMap<CallPath, CallMemory>,
    pub frame_histories: FrameHistoryStore,
    // HACK(Switcher) The switcher keeps a state of its own until PinSemantic
    // redesigns it (`222-Flat Module.md`).
    pub switchers: HashMap<(CallPath, OpIndex), SwitcherState>,
    /// What an op keeps between frames that is no output - a video
    /// decoder's cursor - per call and op.
    pub op_states: HashMap<(CallPath, OpIndex), Box<dyn Any + Send>>,
    /// The ops that ran in the last pull of the entry, calls included.
    // TODO(Runtime) A debug window listing them is the viewer `Debug Option.md`
    // wants for the executor, built the first time someone needs to see it.
    pub(super) executed: Vec<(CallPath, OpIndex)>,
}

impl SimulationState {
    pub fn new() -> Self {
        static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(0);
        Self {
            instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            calls: HashMap::new(),
            frame_histories: FrameHistoryStore::default(),
            switchers: HashMap::new(),
            op_states: HashMap::new(),
            executed: Vec::new(),
        }
    }

    pub fn begin_pull(&mut self) {
        self.executed.clear();
    }

    /// The ops of the entry function that ran in the last pull.
    #[cfg(test)]
    pub fn executed_ops(&self) -> Vec<OpIndex> {
        self.executed
            .iter()
            .filter(|(path, _)| *path == CallPath::entry())
            .map(|(_, op)| *op)
            .collect()
    }
}

/// What a call keeps between pulls.
#[derive(Debug)]
pub(super) struct CallMemory {
    /// The last outputs of the output op and of the sinks. The output op's
    /// is what the call returns; a sink's proves its effect - writing this
    /// simulation's ring - happened under its key, which a store entry,
    /// written by any simulation, cannot.
    pub(super) root_outputs: Vec<Option<Arc<KeyedOutputs>>>,
    /// The last pull's keys: an output is published only when its key is
    /// the same as last pull's, since a key that changes every pull is never
    /// asked for again.
    pub(super) previous_keys: Vec<Option<Key>>,
}

impl CallMemory {
    pub(super) fn new(op_count: usize) -> Self {
        Self {
            root_outputs: vec![None; op_count],
            previous_keys: vec![None; op_count],
        }
    }
}
