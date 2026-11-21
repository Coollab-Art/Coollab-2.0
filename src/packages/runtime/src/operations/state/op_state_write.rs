use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// Writes `next` as the value of the state `id` in this step. A sink:
/// nothing reads it, it outputs nothing, and a render never runs it.
///
/// The state lives in the simulation, under the call the op runs in, reached
/// through the context; the function declares it (`Function::states`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpStateWrite {
    // TODO(Feedback) maybe nice to show the state id in the label?
    pub label: Option<String>,
    pub id: StateId,
    /// Typed as the state's declared data type, which only the declaration says.
    /// The step is read from the simulation, not an input: only `next` and
    /// the seed's arguments key the op, so an unchanged value is a cache hit
    /// and writes no redundant entry.
    pub next: UntypedInputPin,
    /// What the state's reads call its seed with, whose key stamps the
    /// entry (`OpStateRead::seed_arguments`): only their key is read.
    pub seed_arguments: Vec<UntypedInputPin>,
}

impl Execute for OpStateWrite {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        // The `Data` itself, not a view of it: holding it is what keeps a
        // pooled allocation alive across steps, and what keeps any op from
        // writing into it: a write goes in place only into an allocation its
        // writer holds alone (`225-Ownership and In-Place Writes.md`).
        let next = ctx.resolve_keyed(self.next.from)?;
        let seeded_with = seed_arguments_key(
            self.seed_arguments
                .iter()
                .map(|pin| ctx.input_key(pin.from)),
        )?;
        ctx.write_state(self.id, next, seeded_with)?;
        // No output: the call's root output (`CallMemory::root_outputs`) still
        // records, under this op's key, that the write ran, and nothing reads
        // a sink's data - returning it would only hold the allocation once more.
        Ok(ExecuteOutcome::Ready(vec![]))
    }
}

impl OpTraits for OpStateWrite {
    const TRAITS: Traits<Self> = Traits {
        sink: true,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
