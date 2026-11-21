use crate::buffer_data::storage_buffer_spec;
use crate::prelude::*;

/// A column of `length` zeros on the GPU, each stored as `element`: a reused
/// buffer holds garbage, and a pass accumulating into one needs a known
/// start. Cleared in the frame's encoder.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpZeroedBuffer {
    pub label: Option<String>,
    pub element: Encoding,
    /// Known on the CPU, which sizes the buffer.
    pub length: InputPin<DtyCount>,
}

impl Execute for OpZeroedBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let length = ctx
            .resolve(&self.length)?
            .known()
            .map(u64::from)
            .ok_or_else(|| {
                unsupported_error!(
                    "a buffer as long as a count only the GPU knows, which sizes nothing on the CPU"
                )
            })?;
        if length == 0 {
            return Err(user_error!("an empty buffer cannot be bound to a shader")
                .fix("give it at least one element"));
        }
        let size_in_bytes = length * buffer_element_size_in_bytes(&self.element)?;
        let buffer = ctx
            .shared
            .store
            .acquire_buffer(ctx.shared.gpu, &storage_buffer_spec(size_in_bytes))?;
        ctx.shared
            .frame
            .encoder()
            .clear_buffer(&buffer, 0, Some(size_in_bytes));
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_gpu(ctx.output_key(0), buffer, size_in_bytes, self.element)?,
        )]))
    }
}

impl OpTraits for OpZeroedBuffer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
