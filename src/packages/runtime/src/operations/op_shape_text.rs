use crate::prelude::*;
use values::prelude::{EnumValueBridge, Value};

/// Horizontal text alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, values::EnumValueBridge)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    Justified,
}

impl TextAlign {
    fn to_cosmic(self) -> cosmic_text::Align {
        match self {
            TextAlign::Left => cosmic_text::Align::Left,
            TextAlign::Center => cosmic_text::Align::Center,
            TextAlign::Right => cosmic_text::Align::Right,
            TextAlign::Justified => cosmic_text::Align::Justified,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OpShapeTextDesc {
    pub label: Option<String>,
    pub font_system: InputPin<crate::prelude::Data>,
    pub text: InputPin<values::prelude::RichTextValue>,
    pub line_height_multiplier: InputPin<f32>,
    pub letter_spacing: InputPin<f32>,
    pub letter_spacing_unit: InputPin<String>,
    pub alignment: InputPin<dtype::Enum>,
    /// Maximum line width in pixels. Values <= 0 mean unbounded (no wrapping,
    /// alignment has no visible effect).
    pub max_width: InputPin<f32>,
    pub max_width_unit: InputPin<String>,
}

impl OpShapeTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![
            self.font_system.from,
            self.text.from,
            self.line_height_multiplier.from,
            self.letter_spacing.from,
            self.letter_spacing_unit.from,
            self.alignment.from,
            self.max_width.from,
            self.max_width_unit.from,
        ]
    }
}

#[derive(Debug)]
pub struct OpShapeText {
    desc: OpShapeTextDesc,
}

impl OpShapeText {
    pub fn new(desc: &OpShapeTextDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

fn resolve_enum<T: EnumValueBridge>(ctx: &GpuContext, pin: InputPin<dtype::Enum>) -> Result<T> {
    let value = ctx.resolve_value(pin.from)?;
    T::from_value(&value).map_err(|e| format!("ShapeText: {e}").into())
}

impl Operation for OpShapeText {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("ShapeText")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let font_system_data = ctx.resolve_data(self.desc.font_system.from)?;
        let text_value = ctx.resolve_value(self.desc.text.from)?;
        let lh_mult_value = ctx.resolve_value(self.desc.line_height_multiplier.from)?;
        let ls_value = ctx.resolve_value(self.desc.letter_spacing.from)?;
        let ls_unit_value = ctx.resolve_value(self.desc.letter_spacing_unit.from)?;
        let alignment: TextAlign = resolve_enum(ctx, self.desc.alignment.clone())?;
        let max_width_value = ctx.resolve_value(self.desc.max_width.from)?;
        let mw_unit_value = ctx.resolve_value(self.desc.max_width_unit.from)?;

        let font_system_arc = match font_system_data {
            Data::FontSystem(fs) => fs,
            _ => return Err("OpShapeText: Expected FontSystem input".into()),
        };
        let rich_text = match text_value {
            Value::RichText(rt) => rt.0,
            _ => return Err("OpShapeText: Expected RichText input".into()),
        };
        let line_height_multiplier = match lh_mult_value {
            Value::Float(f) => f.0,
            _ => return Err("OpShapeText: Expected Float input for line_height_multiplier".into()),
        };
        let letter_spacing = match ls_value {
            Value::Float(f) => f.0,
            _ => return Err("OpShapeText: Expected Float input for letter_spacing".into()),
        };
        let letter_spacing_unit = match ls_unit_value {
            Value::String(s) => s.0.to_lowercase(),
            _ => return Err("OpShapeText: Expected String input for letter_spacing_unit".into()),
        };
        let max_width = match max_width_value {
            Value::Float(f) => f.0,
            _ => return Err("OpShapeText: Expected Float input for max_width".into()),
        };
        let max_width_unit = match mw_unit_value {
            Value::String(s) => s.0.to_lowercase(),
            _ => return Err("OpShapeText: Expected String input for max_width_unit".into()),
        };

        // Construct full string and keep track of byte mapping
        let mut full_text = String::with_capacity(rich_text.len() * 4);
        let mut byte_to_char_index = Vec::new();
        for (i, rich_char) in rich_text.iter().enumerate() {
            let start_len = full_text.len();
            full_text.push(rich_char.character);
            let char_len = full_text.len() - start_len;
            for _ in 0..char_len {
                byte_to_char_index.push(i);
            }
        }

        let mut font_system = font_system_arc.lock().unwrap();
        // Use a default metrics for the buffer, each span will override it
        let mut buffer = cosmic_text::Buffer::new(&mut font_system, cosmic_text::Metrics::new(16.0, 16.0 * line_height_multiplier));
        
        let canvas_h = ctx.render_size.height.max(1) as f32;
        let base_font_size = 16.0; // Standard base size for em/rem

        let max_width_px = match max_width_unit.as_str() {
            "vh" => (max_width / 100.0) * canvas_h,
            "em" => max_width * base_font_size,
            _ => max_width, // px or fallback
        };

        let width = if max_width_px > 0.0 { Some(max_width_px) } else { None };
        buffer.set_size(width, None);

        // Build spans
        let mut spans = Vec::with_capacity(rich_text.len());
        let mut current_byte = 0;
        for rich_char in rich_text.iter() {
            let char_len = rich_char.character.len_utf8();
            let span_str = &full_text[current_byte..current_byte + char_len];
            current_byte += char_len;

            let pixel_size = match rich_char.font_unit {
                values::prelude::FontUnit::Px => rich_char.font_size,
                values::prelude::FontUnit::Vh => (rich_char.font_size / 100.0) * canvas_h,
                values::prelude::FontUnit::Em => rich_char.font_size * base_font_size,
            };

            let letter_spacing_px = match letter_spacing_unit.as_str() {
                "vh" => (letter_spacing / 100.0) * canvas_h,
                "em" => letter_spacing * pixel_size, // Relative to the character's font size
                _ => letter_spacing, // px or fallback
            };

            let attrs = cosmic_text::Attrs::new()
                .weight(if rich_char.bold { cosmic_text::Weight::BOLD } else { cosmic_text::Weight::NORMAL })
                .style(if rich_char.italic { cosmic_text::Style::Italic } else { cosmic_text::Style::Normal })
                .metrics(cosmic_text::Metrics::new(pixel_size, pixel_size * line_height_multiplier))
                .letter_spacing(letter_spacing_px);
            
            spans.push((span_str, attrs));
        }

        buffer.set_rich_text(spans.into_iter(), &cosmic_text::Attrs::new(), cosmic_text::Shaping::Advanced, None);

        for line in buffer.lines.iter_mut() {
            line.set_align(Some(alignment.to_cosmic()));
        }
        buffer.shape_until_scroll(&mut font_system, false);

        let mut glyphs = Vec::new();
        let mut max_x = 0.0f32;
        let mut max_y = 0.0f32;

        for run in buffer.layout_runs() {
            for glyph in run.glyphs.iter() {
                let physical = glyph.physical((0., 0.), 1.0);
                
                // Map back to RichChar for animation properties
                let char_idx = byte_to_char_index.get(glyph.start).copied().unwrap_or(0);
                let rich_char = rich_text.get(char_idx);
                let (translation, scale, rotation, color) = if let Some(rc) = rich_char {
                    (rc.translation, rc.scale, rc.rotation, rc.color)
                } else {
                    ([0.0, 0.0], [1.0, 1.0], 0.0, [1.0, 1.0, 1.0, 1.0])
                };

                glyphs.push(crate::prelude::TextGlyph {
                    physical_x: physical.x as f32,
                    physical_y: physical.y as f32,
                    line_y: run.line_y,
                    cache_key: physical.cache_key,
                    color_opt: glyph.color_opt,
                    translation,
                    scale,
                    rotation,
                    color,
                });
                max_x = max_x.max(physical.x as f32 + glyph.w);
            }
            // Use run.line_y (top of this line) + line_height for the total height.
            max_y = max_y.max(run.line_y + run.line_height);
        }

        let layout = crate::prelude::TextLayoutData {
            glyphs,
            size: [max_x, max_y],
        };

        Ok(Data::TextLayout(std::sync::Arc::new(layout)))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
