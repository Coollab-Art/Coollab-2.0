use crate::operations::text::font_unit_pin::{DtyFontUnit, resolve_font_unit};
use crate::prelude::*;
use values::prelude::{FontUnit, Value};

/// The styling pins shared by the text-to-rich-text conversion ops
/// (`OpPlainTextToRichText`, `OpMarkdownToRichText`): the uniform style every
/// produced `RichChar` starts with.
#[derive(Debug, Clone)]
pub struct RichTextStyle {
    pub font_size: InputPin<DtyFloat>,
    pub font_unit: InputPin<DtyFontUnit>,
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
            return Err(user_error!("rich-text style expects a Float for font_size"));
        };
        let Value::Color(color) = ctx.resolve_value(self.color.from)? else {
            return Err(user_error!("rich-text style expects a Color input"));
        };
        Ok(ResolvedRichTextStyle {
            font_size: font_size.0 as f32,
            font_unit: resolve_font_unit(ctx, &self.font_unit)?,
            color: [color.r, color.g, color.b, color.a],
        })
    }
}
