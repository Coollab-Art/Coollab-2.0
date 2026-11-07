use crate::operations::text::font_unit_pin::DtyFontUnit;
use crate::prelude::*;
use values::prelude::FontUnit;

/// The styling pins shared by the text-to-rich-text conversion ops
/// (`OpPlainTextToRichText`, `OpMarkdownToRichText`): the uniform style every
/// produced `RichChar` starts with.
#[derive(Debug, Clone, Hash)]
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
        let font_size = ctx.resolve(&self.font_size)?;
        let color = ctx.resolve(&self.color)?;
        Ok(ResolvedRichTextStyle {
            font_size: font_size.0 as f32,
            font_unit: ctx.resolve_enum(&self.font_unit)?,
            color: [color.r, color.g, color.b, color.a],
        })
    }
}
