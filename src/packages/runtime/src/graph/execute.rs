use super::key_pass::{KeyContext, KeyKind, PredictedCalls};
use crate::jobs::{Job, Placeholder};
use crate::prelude::*;
use std::time::Duration;

/// The contract every concrete `Op*` node implements, but the job ops
/// (`ExecuteJob`). The runtime computes every op's key centrally
/// (`graph/key_pass.rs`) and calls `execute()` on the ones whose cached
/// outputs are not under that key. An op is a pure function of its input
/// pins, resolved via the context (`ctx.resolve(&pin)`); the key pass lists
/// the exceptions. An op keeps nothing between executes: what lasts is state
/// of the simulation, reached through the context. GPU work is recorded into
/// the pull's one encoder (`ctx.shared.frame`). New op kinds need a
/// corresponding variant in `crate::operations::Operation`. See
/// `85-IrGraph and OpList.md`, `98-Pure Operations and Derived Versioning.md` and
/// `222-Flat Module.md`.
pub trait Execute {
    /// Run this op, resolving its input pins via `ctx`: its outputs, one
    /// `Data` per output in the order the compiler's node declares them.
    /// What degrades them without failing goes to `ctx.warn`. See
    /// `125-Multi-Output Operations.md`.
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome>;
}

/// The contract of an op whose work is slow - a file read, a decode, a
/// parse: it hands that work to a job, which the key pass asks the pull's
/// jobs about before anything runs (`228-Async Ops as Jobs.md`).
pub trait ExecuteJob {
    /// The job that computes the op's outputs, its input pins resolved via
    /// `ctx`.
    fn job(&self, ctx: &mut GpuContext) -> Result<Job>;
}

/// What running an op gives.
#[derive(Debug)]
pub enum ExecuteOutcome {
    Ready(Vec<Data>),
    /// A function it called has no output yet: a job it waits on is not
    /// done ([`CallOutcome::Pending`]).
    Pending,
}

/// What an op kind is, independently of its configuration and of what it
/// runs in, answered in its own file. No `Default`: a new property is
/// answered by every kind.
pub(crate) struct Traits<Op> {
    /// A root of a pull though nothing reads it: it writes something a later
    /// pull reads.
    pub sink: bool,
    /// Its output is always a call's, which the callee keeps: publishing it
    /// too would keep one output twice.
    pub callee_output: bool,
    /// Instantiation may run it early, when all its inputs are constants
    /// and every function it calls can run then too (`LoadedModule::load`'s
    /// warm-up, on the instantiating thread): it reads nothing a frame
    /// provides and has no effect beyond its outputs.
    pub warmable: bool,
    /// It reads a file, which may be missing or unreadable when the module
    /// loads: a warm-up failing on it leaves it cold, for the frame that
    /// needs it to report.
    pub reads_files: bool,
    /// What a `Live` pull shows for its outputs while they are pending and
    /// it has no previous one: the pull stops a pending input there rather
    /// than passing it on to its readers. `None` passes it on, up to the
    /// call's output, which then shows its previous one
    /// (`228-Async Ops as Jobs.md`).
    pub placeholder_while_pending: fn(&Op) -> Option<Placeholder>,
    /// How its key is made.
    pub key_kind: fn(&Op) -> KeyKind<'_>,
    /// What keys its configuration, given the function holding it: the op
    /// itself, for most kinds (`Operation::config_key`).
    pub config_key: fn(&Op, &Function) -> Result<Key>,
    /// The function each of its call slots runs, given the function holding
    /// it: the one place that says it. Executing and predicting only choose
    /// which slots run.
    pub call_slots: fn(&Op, &Function) -> Result<CallSlots>,
    /// The calls it makes this pull, at its `OpIndex`, in the order it makes
    /// them, as the key pass predicts them before it runs
    /// (`228-Async Ops as Jobs.md`).
    pub predicted_calls: fn(&Op, OpIndex, &KeyContext<'_>) -> Result<PredictedCalls>,
    /// How much audio it reads itself, if it reads the audio input. The
    /// functions it calls answer for themselves
    /// (`Module::max_audio_input_duration`).
    pub audio_input_duration: fn(&Op) -> Option<Duration>,
    /// Why this build cannot run it, if it cannot (a feature left out, a
    /// browser): checked when a module loads, so it fails at instantiation
    /// rather than mid-show.
    pub unsupported: fn() -> Option<Error>,
}

/// An op kind's `Traits`.
pub(crate) trait OpTraits: Sized {
    const TRAITS: Traits<Self>;

    fn traits(&self) -> Traits<Self> {
        Self::TRAITS
    }
}
