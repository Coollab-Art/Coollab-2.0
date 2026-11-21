use crate::prelude::*;

/// A buffer whose storage holds at least `capacity` elements: `buffer`
/// itself when it already does, otherwise its elements copied into a bigger
/// buffer, zeros after them (`BufferData::grown`). What a pool growing does
/// to each of its columns, every step it might grow: a buffer big enough
/// passes through, so whoever writes it next still holds it alone.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpGrowBuffer {
    pub label: Option<String>,
    pub buffer: InputPin<DtyAnyBuffer>,
    /// Known on the CPU, which sizes buffers.
    pub capacity: InputPin<DtyCount>,
}

impl Execute for OpGrowBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let capacity = ctx.resolve(&self.capacity)?.known().internal_context(
            "a buffer grown to a capacity only the GPU knows: the CPU sizes buffers",
        )?;
        let key = ctx.output_key(0);
        let grown =
            ctx.take(&self.buffer)?
                .grown(key, capacity as usize, &mut ctx.frame_context())?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(grown)]))
    }
}

impl OpTraits for OpGrowBuffer {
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
