use super::keying::KeyKind;
use super::plan::Planner;
use crate::jobs::{Job, JobSuccession, Placeholder};
use crate::prelude::*;
use std::time::Duration;

/// The contract every concrete `Op*` implements, but the job ops
/// (`ExecuteJob`). The runtime computes every op's key centrally
/// (`graph/keying.rs`), that of an op making calls from its plan
/// (`graph/plan.rs`), and calls `execute()` on the ones whose cached outputs
/// are not under that key. An op is a pure function of its input
/// pins, resolved via the context (`ctx.resolve(&pin)`); `graph/keying.rs`
/// lists the exceptions. An op keeps nothing between executes: what lasts is state
/// of the simulation, reached through the context. GPU work is recorded into
/// the pull's one encoder (`ctx.shared.frame`). New op kinds need a
/// corresponding variant in `crate::operations::Operation`. See
/// `85-IrGraph and OpList.md`, `98-Pure Operations and Derived Versioning.md` and
/// `222-Flat Module.md`.
pub trait Execute {
    /// Run this op, resolving its input pins via `ctx`: its outputs, one
    /// `Data` per output in the order the compiler's IrNode declares them.
    /// What degrades them without failing goes to `ctx.warn`. See
    /// `125-Multi-Output Operations.md`.
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome>;
}

/// The contract of an op whose work is slow - a file read, a decode, a
/// parse: it hands that work to a job, which the pull asks its jobs about as
/// it decides the op, before anything runs (`228-Async Ops as Jobs.md`).
pub trait ExecuteJob {
    /// The job that computes the op's outputs, its input pins resolved via
    /// `ctx`.
    fn job(&self, ctx: &mut GpuContext) -> Result<Job>;

    /// What a `Live` pull does when it wants a job of a new key while the
    /// op's last one still runs.
    fn succession(&self) -> JobSuccession;
}

/// What running an op gives.
#[derive(Debug)]
pub enum ExecuteOutcome {
    Ready(Vec<Data>),
    /// Its outputs, those no reader wants this pull absent: a call's, whose
    /// callee computes only the outputs its caller reads.
    ReadyExceptUnread(Vec<Option<Data>>),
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
    /// The data type of each of its outputs, in order, when its kind alone
    /// fixes them; `None` when its configuration or what it reads decides
    /// them. What a load knows of an op's outputs before it runs
    /// (`Operation::makes_device_objects`).
    pub output_types: fn() -> Option<Vec<DataType>>,
    /// Instantiation may run it early, when all its inputs are constants
    /// and every function it calls can run then too (`LoadedExecutable::load`'s
    /// warm-up, on the instantiating thread): it reads nothing a frame
    /// provides and has no effect beyond its outputs.
    pub warmable: bool,
    /// It reads a file, which may be missing or unreadable when the
    /// executable loads: a warm-up failing on it leaves it cold, for the frame that
    /// needs it to report.
    pub reads_files: bool,
    /// What a `Live` pull shows for its outputs while they are pending and
    /// it has no previous one: the pull stops a pending input there rather
    /// than passing it on to its readers. `None` passes it on, up to the
    /// call's output, which then shows its previous one
    /// (`228-Async Ops as Jobs.md`).
    pub placeholder_while_pending: fn(&Op) -> Option<Placeholder>,
    /// How its key is made, and whether it makes calls.
    pub keying: Keying<Op>,
    /// How much audio it reads itself, if it reads the audio input. The
    /// functions it calls answer for themselves
    /// (`Executable::max_audio_input_duration`).
    pub audio_input_duration: fn(&Op) -> Option<Duration>,
    /// Why this build cannot run it, if it cannot (a feature left out, a
    /// browser): checked when an executable loads, so it fails at instantiation
    /// rather than mid-show.
    pub unsupported: fn() -> Option<Error>,
}

/// How an op kind's key is made.
pub(crate) enum Keying<Op> {
    /// It makes no call: keyed as its kind says.
    Kind(fn(&Op) -> KeyKind),
    /// It makes calls, which it plans: keyed by what its plan chose and by
    /// its callees' outputs (`graph/plan.rs`).
    Plan(Planner<Op>),
}

/// An op kind's `Traits`.
pub(crate) trait OpTraits: Sized {
    const TRAITS: Traits<Self>;

    fn traits(&self) -> Traits<Self> {
        Self::TRAITS
    }
}
