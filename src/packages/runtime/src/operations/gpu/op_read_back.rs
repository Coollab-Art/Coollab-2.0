use crate::jobs::{Job, JobLane, JobSuccession, JobWork, Placeholder, ReadBackOutputs};
use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::{IntegerValue, Value};

/// What the GPU computed, on the CPU: a buffer - its counted elements, when
/// the GPU counted them - or a count, as an `Integer`. Its readback is a job,
/// awaited off the pull, so the evaluation mode decides: a `Live` pull never
/// waits, showing the latest readback done - one in flight at a time - and
/// its placeholder before the first; an `Await` pull (an export, a test)
/// waits for this step's. See `228-Async Ops as Jobs.md` and `277-GPU Counts and Readback Jobs.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpReadBack {
    pub label: Option<String>,
    /// A buffer or a count.
    pub data: UntypedInputPin,
    /// What a `Live` pull shows before the first readback is done: an empty
    /// buffer, or a count of 0.
    pub placeholder_while_pending: Placeholder,
}

impl ExecuteJob for OpReadBack {
    /// Submits the readback with what the frame recorded so far, and awaits
    /// it.
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let name = ctx.op_label()?.to_owned();
        let work = match ctx.resolve_data(self.data.from)? {
            Data::Buffer(buffer) => JobWork::ReadBack(Box::new(ReadBackOutputs {
                pending: buffer.submit_readback(&mut ctx.frame_context())?,
                into_outputs: |buffer| vec![Data::Buffer(buffer)],
            })),
            Data::Count(count) => {
                let key = ctx.output_key(0);
                JobWork::ReadBack(Box::new(ReadBackOutputs {
                    pending: count.submit_readback(key, &mut ctx.frame_context())?,
                    into_outputs: |count| {
                        vec![Data::Value(Value::Integer(IntegerValue(i64::from(count))))]
                    },
                }))
            }
            other => {
                return Err(internal_error!(
                    "only a buffer or a count is read back, not a {}",
                    <&'static str>::from(&other)
                ));
            }
        };
        Ok(Job {
            name,
            lane: JobLane::Cpu,
            work,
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
        placeholder_while_pending: |op| Some(op.placeholder_while_pending),
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
