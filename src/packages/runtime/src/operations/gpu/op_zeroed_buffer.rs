use crate::prelude::*;
use crate::storage_buffer_data::storage_buffer_spec;

/// A storage buffer of `size_in_bytes` holding zeros: a reused buffer holds
/// garbage, and a pass accumulating into one needs a known start. Cleared in
/// the frame's encoder.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpZeroedBuffer {
    pub label: Option<String>,
    pub size_in_bytes: InputPin<DtyInt>,
}

impl Execute for OpZeroedBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size_in_bytes = u64::from(ctx.resolve_count(&self.size_in_bytes, "size_in_bytes")?);
        if size_in_bytes == 0 || !size_in_bytes.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT) {
            return Err(user_error!(
                "a storage buffer of {size_in_bytes} bytes cannot be bound: its size must be a positive multiple of {}",
                wgpu::COPY_BUFFER_ALIGNMENT
            )
            .fix("size it in whole 32-bit values"));
        }
        let buffer = ctx
            .shared
            .store
            .acquire_buffer(ctx.shared.gpu, &storage_buffer_spec(size_in_bytes))?;
        ctx.shared
            .frame
            .encoder()
            .clear_buffer(&buffer, 0, Some(size_in_bytes));
        Ok(ExecuteOutcome::Ready(vec![Data::StorageBuffer(
            StorageBufferData {
                buffer,
                size_in_bytes,
            },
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
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
