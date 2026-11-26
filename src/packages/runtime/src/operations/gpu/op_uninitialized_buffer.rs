use crate::buffer_data::storage_buffer_spec;
use crate::prelude::*;

/// A buffer on the GPU of `element`s, as many as `length` says, its content
/// whatever its allocation held: what a pass writing every element it uses,
/// up to a count, takes instead of a zeroed buffer it would clear over its
/// whole capacity. Its key chains `like`'s, so it moves with it: given a
/// buffer every step writes, it is a fresh buffer every step, which nothing
/// keeps, so its writer holds it alone and writes it in place. Never the
/// output of another op of the same shape (`KeyKind::Unique`), which two
/// writers would then share.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedBuffer {
    pub element: Encoding,
    pub length: BufferLength,
    pub like: InputPin<DtyAnyBuffer>,
}

/// How many elements an `OpUninitializedBuffer` holds.
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub enum BufferLength {
    /// As many elements as `like` has capacity for.
    Like,
    /// This many, whatever `like` holds.
    Elements(u32),
}

impl Execute for OpUninitializedBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let length = match self.length {
            BufferLength::Like => ctx.resolve(&self.like)?.capacity() as u64,
            BufferLength::Elements(length) => u64::from(length),
        };
        let size_in_bytes = length * buffer_element_size_in_bytes(&self.element)?;
        let buffer = ctx
            .shared
            .store
            .acquire_buffer(ctx.shared.gpu, &storage_buffer_spec(size_in_bytes))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_gpu(ctx.output_key(0), buffer, size_in_bytes, self.element)?,
        )]))
    }
}

impl OpTraits for OpUninitializedBuffer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Unique),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
