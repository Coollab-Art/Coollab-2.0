use super::op_uninitialized_buffer::FreshContent;
use crate::prelude::*;

/// A column of zeros on the GPU, as many as `length` says, each stored as
/// `element`: a reused buffer holds garbage, and a pass accumulating into one
/// needs a known start. Cleared in the frame's encoder.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpZeroedBuffer {
    pub element: Encoding,
    #[input_pins]
    pub length: BufferLength,
}

impl Execute for OpZeroedBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let zeros = self
            .length
            .acquire(ctx, self.element, FreshContent::Zeros)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(zeros)]))
    }
}

impl OpTraits for OpZeroedBuffer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
