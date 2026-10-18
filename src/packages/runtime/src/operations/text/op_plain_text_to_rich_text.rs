use crate::operations::text::rich_text_style::RichTextStyle;
use crate::prelude::*;
use values::prelude::{RichChar, RichTextValue, Value};

#[derive(Debug, Clone)]
pub struct OpPlainTextToRichTextDesc {
    pub label: Option<String>,
    pub text: InputPin<DtyString>,
    pub style: RichTextStyle,
}

impl OpPlainTextToRichTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = vec![self.text.from];
        inputs.extend(self.style.inputs());
        inputs
    }
}

pub type OpPlainTextToRichText = OpPlainTextToRichTextDesc;

impl Operation for OpPlainTextToRichTextDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Plain Text to Rich Text")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let Value::String(text) = ctx.resolve_value(self.text.from)? else {
            return Err(user_error!(
                "Plain-Text-to-Rich-Text expects a String input"
            ));
        };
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

        Ok(vec![Data::Value(Value::RichText(RichTextValue(
            rich_chars,
        )))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
