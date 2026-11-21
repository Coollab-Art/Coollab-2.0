use crate::prelude::*;
use slots::prelude::{IntegerValue, Value};

/// A buffer whose storage holds at least `capacity` elements: `buffer`
/// itself when it already does, otherwise its elements copied into a bigger
/// buffer, zeros after them (`BufferData::grown`); then, as `Integer`s, how
/// many elements `buffer` had storage for, and how many it grew by. What a
/// pool growing does to each of its columns, every step it might grow: a
/// buffer big enough passes through, so whoever writes it next still holds
/// it alone, and the pool's capacity is its buffers', never kept apart from
/// them.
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
        let buffer = ctx.take(&self.buffer)?;
        let previous = buffer.capacity();
        let grown = buffer.grown(key, capacity as usize, &mut ctx.frame_context())?;
        let integer = |value: usize| -> Result<Data> {
            let value = i64::try_from(value)
                .ok()
                .internal_context("a buffer of more elements than an integer holds")?;
            Ok(Data::Value(Value::Integer(IntegerValue(value))))
        };
        let grown_by = integer(grown.capacity() - previous)?;
        Ok(ExecuteOutcome::Ready(vec![
            Data::Buffer(grown),
            integer(previous)?,
            grown_by,
        ]))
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
