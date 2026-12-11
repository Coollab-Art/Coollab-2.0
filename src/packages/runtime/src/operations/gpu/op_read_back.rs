use crate::jobs::{
    Job, JobLane, JobPriority, JobSuccession, JobWork, Placeholder, ReadbackOutput, ReadbackOutputs,
};
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// What the GPU computed, on the CPU: buffers - their counted elements, when
/// the GPU counted them - and counts, as `Integer`s, beside the single values
/// a Table holds for its whole, as they are, one output per input,
/// each an option, holding nothing before the first readback landed.
/// Its readbacks are one job, all copied in one submit, so every output is of
/// one step: a Table's columns read back together keep one length. The job is
/// awaited off the pull, so the evaluation mode decides: a `Live` pull never
/// waits, showing the latest readback done - one in flight at a time - and
/// nothing read back before the first (`Placeholder::NothingReadBack`), never
/// data standing for it; an `Await` pull (an export, a test) waits for this
/// step's. See `228-Async Ops as Jobs.md` and
/// `277-GPU Counts and Readback Jobs.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpReadBack {
    /// Each a buffer, a count or a single value.
    pub data: Vec<UntypedInputPin>,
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
                    value @ Data::Value(_) => ReadbackOutput::on_the_cpu(value),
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
            priority: JobPriority::Awaited,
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
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |op| {
            Some(Placeholder::NothingReadBack {
                parts: op.data.len(),
            })
        },
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
