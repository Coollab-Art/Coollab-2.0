use crate::prelude::*;

/// How many elements a buffer of any kind holds - a Table's row count, read
/// off one of its columns: known on the CPU, or the GPU's count of a buffer
/// counted there, never read back.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpElementCount {
    pub label: Option<String>,
    pub buffer: InputPin<DtyAnyBuffer>,
}

impl Execute for OpElementCount {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let count = ctx.resolve(&self.buffer)?.count()?;
        Ok(ExecuteOutcome::Ready(vec![Data::Count(count)]))
    }
}

impl OpTraits for OpElementCount {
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
