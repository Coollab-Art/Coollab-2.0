use crate::operations::text::font_unit_pin::DtyFontUnit;
use crate::prelude::*;
use values::prelude::{FontUnit, RichChar};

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

    /// `character` in this style, not yet animated.
    pub fn rich_char(&self, character: char, bold: bool, italic: bool) -> RichChar {
        RichChar {
            character,
            bold,
            italic,
            font_size: self.font_size,
            font_unit: self.font_unit,
            color: self.color,
            translation: [0.0, 0.0],
            scale: [1.0, 1.0],
            rotation: 0.0,
        }
    }
}
