use crate::prelude::*;
use values::prelude::{Value, RichChar, RichTextValue};

#[derive(Debug, Clone)]
pub struct OpPlainTextToRichTextDesc {
    pub label: Option<String>,
    pub text: InputPin<String>,
    pub font_size: InputPin<f32>,
    pub color: InputPin<crate::prelude::Data>, // Should be InputPin<dtype::Color>, but let's use Data
}

impl OpPlainTextToRichTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.text.from, self.font_size.from, self.color.from]
    }
}

#[derive(Debug)]
pub struct OpPlainTextToRichText {
    desc: OpPlainTextToRichTextDesc,
}

impl OpPlainTextToRichText {
    pub fn new(desc: &OpPlainTextToRichTextDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

impl Operation for OpPlainTextToRichText {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("PlainTextToRichText")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let text_value = ctx.resolve_value(self.desc.text.from)?;
        let font_size_value = ctx.resolve_value(self.desc.font_size.from)?;
        let color_value = ctx.resolve_value(self.desc.color.from)?;

        let text = match text_value {
            Value::String(s) => s.0,
            _ => return Err("OpPlainTextToRichText: Expected String input".into()),
        };
        let font_size = match font_size_value {
            Value::Float(f) => f.0,
            _ => return Err("OpPlainTextToRichText: Expected Float input for font_size".into()),
        };
        let color = match color_value {
            Value::Color(c) => c,
            _ => return Err("OpPlainTextToRichText: Expected Color input".into()),
        };

        let rich_chars: Vec<RichChar> = text
            .chars()
            .map(|c| RichChar {
                character: c,
                bold: false,
                italic: false,
                font_size,
                color: [color.r, color.g, color.b, color.a],
                translation: [0.0, 0.0],
                scale: [1.0, 1.0],
                rotation: 0.0,
            })
            .collect();

        Ok(Data::Value(Value::RichText(RichTextValue(rich_chars))))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
