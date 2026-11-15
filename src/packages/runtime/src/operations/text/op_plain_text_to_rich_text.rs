use crate::operations::text::rich_text_style::RichTextStyle;
use crate::prelude::*;
use values::prelude::{RichTextValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPlainTextToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyString>,
    pub font_size: InputPin<DtyFloat>,
    pub font_unit: InputPin<DtyFontUnit>,
    pub color: InputPin<DtyColor>,
}

impl Execute for OpPlainTextToRichText {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let text = ctx.resolve(&self.text)?;
        let style = RichTextStyle::resolve(ctx, &self.font_size, &self.font_unit, &self.color)?;

        let rich_chars = text
            .0
            .chars()
            .map(|character| style.rich_char(character, false, false))
            .collect();

        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::RichText(
            RichTextValue(rich_chars),
        ))]))
    }
}

impl OpTraits for OpPlainTextToRichText {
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
