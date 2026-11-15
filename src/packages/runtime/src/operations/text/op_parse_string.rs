use crate::prelude::*;
use values::prelude::{StringValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpParseString {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl Execute for OpParseString {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let bytes = ctx.resolve(&self.data)?.0;
        let string = String::from_utf8(bytes.to_vec())
            .context("ParseString failed to parse bytes as UTF-8")?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::String(
            StringValue(string),
        ))]))
    }
}

impl OpTraits for OpParseString {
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
