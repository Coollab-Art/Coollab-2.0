use crate::prelude::*;

/// An integer as a count a pass dispatches or draws, known on the CPU: the
/// conversion the compiler inserts wherever an `Integer` reaches a `Count`
/// pin. A user error on a negative integer, or one past what a count holds,
/// naming the pin it feeds.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpCountFromInteger {
    pub label: Option<String>,
    pub integer: InputPin<DtyInteger>,
    /// The name of the pin the count feeds, for the user error.
    pub fed_pin: String,
}

impl Execute for OpCountFromInteger {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let count = ctx.resolve_u32(&self.integer, &self.fed_pin)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Count(CountData::Known(
            count,
        ))]))
    }
}

impl OpTraits for OpCountFromInteger {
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
