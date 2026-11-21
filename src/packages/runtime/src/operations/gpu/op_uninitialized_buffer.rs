use crate::buffer_data::storage_buffer_spec;
use crate::prelude::*;

/// A buffer on the GPU of `element`s, as many as `like` has storage for, its
/// content whatever its allocation held: what a pass writing every element
/// it uses, up to a count, takes instead of a zeroed buffer it would clear
/// over its whole capacity. Its key chains `like`'s, so it moves with what
/// sizes it: given a buffer every step writes, it is a fresh buffer every
/// step, which nothing keeps, so its writer holds it alone and writes it in
/// place.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedBuffer {
    pub label: Option<String>,
    pub element: Encoding,
    pub like: InputPin<DtyAnyBuffer>,
}

impl Execute for OpUninitializedBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let capacity = ctx.resolve(&self.like)?.capacity();
        if capacity == 0 {
            return Err(internal_error!(
                "an uninitialized buffer sized like an empty one: no shader binds it"
            ));
        }
        let size_in_bytes = capacity as u64 * buffer_element_size_in_bytes(&self.element)?;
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
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
