use crate::prelude::*;
use slots::prelude::{BoolValue, EventValue, Value};

/// An event firing on each step `condition` holds: what turns a computed
/// truth into a trigger.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpEventWhen {
    pub condition: InputPin<DtyBool>,
}

impl Execute for OpEventWhen {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let BoolValue(condition) = ctx.resolve(&self.condition)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Event(
            EventValue::triggered_if(condition),
        ))]))
    }
}

impl OpTraits for OpEventWhen {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyEvent::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
