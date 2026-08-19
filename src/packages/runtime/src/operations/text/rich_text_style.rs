use crate::prelude::*;
use values::prelude::{FontUnit, Value};

/// The styling pins shared by the text-to-rich-text conversion ops
/// (`OpPlainTextToRichText`, `OpMarkdownToRichText`): the uniform style every
/// produced `RichChar` starts with.
#[derive(Debug, Clone)]
pub struct RichTextStyle {
    pub font_size: InputPin<DtyFloat>,
    /// One of `"px"`, `"vh"`, `"em"` (case-insensitive; anything else falls back
    /// to pixels).
    pub font_unit: InputPin<DtyString>,
    pub color: InputPin<DtyColor>,
}

/// The style with its pins resolved for this frame.
pub struct ResolvedRichTextStyle {
    pub font_size: f32,
    pub font_unit: FontUnit,
    pub color: [f32; 4],
}

impl RichTextStyle {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.font_size.from, self.font_unit.from, self.color.from]
    }

    pub fn resolve(&self, ctx: &GpuContext) -> Result<ResolvedRichTextStyle> {
        let Value::Float(font_size) = ctx.resolve_value(self.font_size.from)? else {
            return Err("rich-text style expects a Float for font_size".into());
        };
        let Value::String(font_unit) = ctx.resolve_value(self.font_unit.from)? else {
            return Err("rich-text style expects a String for font_unit".into());
        };
        let Value::Color(color) = ctx.resolve_value(self.color.from)? else {
            return Err("rich-text style expects a Color input".into());
        };
        Ok(ResolvedRichTextStyle {
            font_size: font_size.0 as f32,
            font_unit: parse_font_unit(&font_unit.0),
            color: [color.r, color.g, color.b, color.a],
        })
    }
}

pub fn parse_font_unit(unit: &str) -> FontUnit {
    match unit.to_lowercase().as_str() {
        "vh" => FontUnit::Vh,
        "em" => FontUnit::Em,
        _ => FontUnit::Px,
    }
}
