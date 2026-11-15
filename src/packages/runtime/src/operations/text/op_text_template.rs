use super::Segment;
use crate::prelude::*;
use values::prelude::*;

/// Assembles text from literal parts and `{name}` placeholders, baked into
/// `segments` by codegen; its label is the template as the author wrote it. It
/// makes no formatting decision of its own - every input is already text,
/// produced by the conversion node that owns that type's formatting options
/// (`OpFloatToText`). See `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpTextTemplate {
    pub label: Option<String>,
    pub segments: Vec<Segment>,
    /// One per distinct `{name}` the template references.
    pub inputs: Vec<InputPin<DtyString>>,
}

impl Execute for OpTextTemplate {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let mut text = String::new();
        for segment in &self.segments {
            match segment {
                Segment::Literal(literal) => text.push_str(literal),
                Segment::Input(index) => {
                    let input = self.inputs.get(*index).with_internal_context(|| {
                        format!("a template reads input {index}, of {}", self.inputs.len())
                    })?;
                    text.push_str(&ctx.resolve(input)?.0);
                }
            }
        }
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::String(
            StringValue(text),
        ))]))
    }
}

impl OpTraits for OpTextTemplate {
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
