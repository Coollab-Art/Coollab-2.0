use crate::operations::text::font_unit_pin::DtyFontUnit;
use crate::prelude::*;
use values::prelude::FontUnit;

/// The uniform style every `RichChar` a text-to-rich-text conversion op
/// (`OpPlainTextToRichText`, `OpMarkdownToRichText`) produces starts with,
/// its pins resolved for this frame.
pub struct RichTextStyle {
    pub font_size: f32,
    pub font_unit: FontUnit,
    pub color: [f32; 4],
}

impl RichTextStyle {
    pub fn resolve(
        ctx: &GpuContext,
        font_size: &InputPin<DtyFloat>,
        font_unit: &InputPin<DtyFontUnit>,
        color: &InputPin<DtyColor>,
    ) -> Result<Self> {
        let font_size = ctx.resolve(font_size)?;
        let color = ctx.resolve(color)?;
        Ok(Self {
            font_size: font_size.0 as f32,
            font_unit: ctx.resolve_enum(font_unit)?,
            color: [color.r, color.g, color.b, color.a],
        })
    }
}
