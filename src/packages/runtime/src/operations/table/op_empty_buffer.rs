use crate::prelude::*;

/// A buffer of no Number, on the CPU, in F32: what a state of a buffer starts at before its first
/// write (a spectrum's smoothed levels).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpEmptyBuffer {}

impl Execute for OpEmptyBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), Vec::<f32>::new()),
        )]))
    }
}

impl OpTraits for OpEmptyBuffer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        unsupported: || None,
    };
}
