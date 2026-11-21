use crate::jobs::{
    Job, JobLane, JobSuccession, JobWork, Placeholder, ReadbackOutput, ReadbackOutputs,
    ReadbackPlaceholder,
};
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// What the GPU computed, on the CPU: buffers - their counted elements, when
/// the GPU counted them - and counts, as `Integer`s, one output per input.
/// Its readbacks are one job, all copied in one submit, so every output is of
/// one step: a Table's columns read back together keep one length. The job is
/// awaited off the pull, so the evaluation mode decides: a `Live` pull never
/// waits, showing the latest readback done - one in flight at a time - and
/// its placeholder before the first; an `Await` pull (an export, a test)
/// waits for this step's. See `228-Async Ops as Jobs.md` and
/// `277-GPU Counts and Readback Jobs.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpReadBack {
    pub label: Option<String>,
    /// Each a buffer or a count.
    pub data: Vec<UntypedInputPin>,
    /// What a `Live` pull shows for each input before the first readback is
    /// done: an empty buffer, or a count of 0. For a buffer no readback
    /// brings back empty, the empty one is how its reader tells "nothing
    /// read back yet" (`OpPoolSnapshot`'s counters).
    pub placeholders_while_pending: Vec<ReadbackPlaceholder>,
}

impl ExecuteJob for OpReadBack {
    /// Records every readback, then submits them with what the frame
    /// recorded so far, and awaits them.
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let name = ctx.op_label()?.to_owned();
        let outputs = (self.data.iter())
            .map(|pin| {
                Ok(match ctx.resolve_data(pin.from)? {
                    Data::Buffer(buffer) => {
                        ReadbackOutput::Buffer(buffer.record_readback(&mut ctx.frame_context())?)
                    }
                    Data::Count(count) => {
                        ReadbackOutput::Count(count.record_readback(&mut ctx.frame_context())?)
                    }
                    other => {
                        return Err(internal_error!(
                            "only a buffer or a count is read back, not a {}",
                            <&'static str>::from(&other)
                        ));
                    }
                })
            })
            .collect::<Result<Vec<_>>>()?;
        ctx.shared.frame.flush()?;
        Ok(Job {
            name,
            lane: JobLane::Cpu,
            work: JobWork::Readback(Box::new(ReadbackOutputs(outputs))),
        })
    }

    fn succession(&self) -> JobSuccession {
        JobSuccession::OneInFlight
    }
}

impl OpTraits for OpReadBack {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |op| {
            Some(Placeholder::Readback(op.placeholders_while_pending.clone()))
        },
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
