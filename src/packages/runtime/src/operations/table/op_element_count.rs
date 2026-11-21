use crate::prelude::*;
use slots::prelude::{IntegerValue, Value};

/// How many elements a buffer of any kind holds - a Table's row count, read
/// off one of its columns.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpElementCount {
    pub label: Option<String>,
    pub buffer: InputPin<DtyAnyBuffer>,
}

impl Execute for OpElementCount {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let count = ctx.resolve(&self.buffer)?.len();
        let count = i64::try_from(count)
            .with_internal_context(|| format!("a buffer of {count} elements"))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Integer(
            IntegerValue(count),
        ))]))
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
