use crate::operations::text::rich_text_style::RichTextStyle;
use crate::prelude::*;
use values::prelude::{RichChar, RichTextValue, Value};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPlainTextToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyString>,
    #[input_pins]
    pub style: RichTextStyle,
}

impl Execute for OpPlainTextToRichText {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let text = ctx.resolve(&self.text)?;
        let style = self.style.resolve(ctx)?;

        let rich_chars: Vec<RichChar> = text
            .0
            .chars()
            .map(|character| RichChar {
                character,
                bold: false,
                italic: false,
                font_size: style.font_size,
                font_unit: style.font_unit,
                color: style.color,
                translation: [0.0, 0.0],
                scale: [1.0, 1.0],
                rotation: 0.0,
            })
            .collect();

        Ok(OpOutput::Ready(vec![Data::Value(Value::RichText(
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
        audio_input_duration: |_| None,
    };
}
