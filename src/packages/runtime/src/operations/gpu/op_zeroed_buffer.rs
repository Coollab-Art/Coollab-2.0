use crate::buffer_data::storage_buffer_spec;
use crate::prelude::*;

/// A column of `length` zeros on the GPU, each stored as `element`: a reused
/// buffer holds garbage, and a pass accumulating into one needs a known
/// start. Cleared in the frame's encoder. A length only the GPU knows sizes
/// the buffer by its capacity, and is the column's length too: a column of a
/// Table whose rows the GPU counts.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpZeroedBuffer {
    pub label: Option<String>,
    pub element: Encoding,
    pub length: InputPin<DtyCount>,
}

impl Execute for OpZeroedBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let length = ctx.resolve(&self.length)?;
        let capacity = match &length {
            CountData::Known(length) => *length,
            CountData::OnGpu(count) if count.capacity() == u32::MAX => {
                return Err(internal_error!(
                    "a zeroed buffer as long as a count on the GPU that counts no buffer: nothing sizes it"
                ));
            }
            CountData::OnGpu(count) => count.capacity(),
        };
        if capacity == 0 {
            return Err(user_error!("an empty buffer cannot be bound to a shader")
                .fix("give it at least one element"));
        }
        let size_in_bytes = u64::from(capacity) * buffer_element_size_in_bytes(&self.element)?;
        let buffer = ctx
            .shared
            .store
            .acquire_buffer(ctx.shared.gpu, &storage_buffer_spec(size_in_bytes))?;
        ctx.shared
            .frame
            .encoder()
            .clear_buffer(&buffer, 0, Some(size_in_bytes));
        let key = ctx.output_key(0);
        let zeros = match length {
            CountData::Known(_) => BufferData::from_gpu(key, buffer, size_in_bytes, self.element)?,
            CountData::OnGpu(count) => {
                BufferData::from_gpu_counted(key, buffer, size_in_bytes, self.element, count)?
            }
        };
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(zeros)]))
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
