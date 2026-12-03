use crate::buffer_data::storage_buffer_spec;
use crate::prelude::*;

/// A buffer on the GPU of `element`s, as many as `length` says, its content
/// whatever its allocation held: what a pass writing every element it uses,
/// up to a count, takes instead of a zeroed buffer it would clear over its
/// whole capacity. A fresh buffer every step, whatever its length reads:
/// nothing keeps it, nor shares it with another op of the same shape, so its
/// writer holds it alone and writes it in place (`KeyKind::Fresh`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedBuffer {
    pub element: Encoding,
    #[input_pins]
    pub length: BufferLength,
}

/// How many elements a fresh buffer holds (`OpUninitializedBuffer`,
/// `OpZeroedBuffer`).
#[derive(Debug, Clone, Hash, InputPins)]
pub enum BufferLength {
    /// As many as this buffer has capacity for, which only lends it its
    /// length.
    Like(InputPin<DtyAnyBuffer>),
    /// As many as this count, at least one. A count only the GPU knows sizes
    /// the buffer by its capacity, and stays its length: a column of a Table
    /// whose rows the GPU counts.
    Count(InputPin<DtyCount>),
    /// This many.
    Elements(u32),
}

impl BufferLength {
    /// A buffer of this length of `element`s, fresh from the store, as
    /// `ctx`'s output 0.
    pub(crate) fn acquire(
        &self,
        ctx: &mut GpuContext,
        element: Encoding,
        content: FreshContent,
    ) -> Result<BufferData> {
        let (length, gpu_count) = match self {
            Self::Like(like) => (ctx.resolve(like)?.capacity() as u64, None),
            Self::Count(count) => match ctx.resolve(count)? {
                CountData::Known(length) => (u64::from(length), None),
                CountData::OnGpu(count) if count.capacity() == u32::MAX => {
                    return Err(internal_error!(
                        "a buffer as long as a count on the GPU that counts no buffer: nothing sizes it"
                    ));
                }
                CountData::OnGpu(count) => (u64::from(count.capacity()), Some(count)),
            },
            Self::Elements(length) => (u64::from(*length), None),
        };
        let size_in_bytes = length * buffer_element_size_in_bytes(&element)?;
        let buffer = ctx
            .shared
            .store
            .acquire_buffer(ctx.shared.gpu, &storage_buffer_spec(size_in_bytes))?;
        if let FreshContent::Zeros = content {
            ctx.shared
                .frame
                .encoder()
                .clear_buffer(&buffer, 0, Some(size_in_bytes));
        }
        let key = ctx.output_key(0);
        match gpu_count {
            None => BufferData::from_gpu(key, buffer, size_in_bytes, element),
            Some(count) => BufferData::from_gpu_counted(key, buffer, size_in_bytes, element, count),
        }
    }
}

/// What a fresh buffer holds.
pub(crate) enum FreshContent {
    /// Whatever its allocation held.
    Undefined,
    /// Zeros, cleared in the frame's encoder.
    Zeros,
}

impl Execute for OpUninitializedBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer = self
            .length
            .acquire(ctx, self.element, FreshContent::Undefined)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(buffer)]))
    }
}

impl OpTraits for OpUninitializedBuffer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Fresh),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
