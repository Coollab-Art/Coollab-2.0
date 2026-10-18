use crate::operations::text::font_unit_pin::{DtyFontUnit, resolve_font_unit};
use crate::operations::text::op_animate_text_fall::resolve_float;
use crate::prelude::*;
use runtime_derive::EnumDataType;
use values::EnumValueBridge;
use values::prelude::{FontUnit, Value};

/// Horizontal text alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumValueBridge, EnumDataType)]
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

/// The base size the `Em` unit multiplies.
const BASE_FONT_SIZE: f32 = 16.0;

#[derive(Debug, Clone)]
pub struct OpShapeTextDesc {
    pub label: Option<String>,
    pub font_system: InputPin<DtyFontSystem>,
    pub text: InputPin<DtyRichText>,
    pub line_height_multiplier: InputPin<DtyFloat>,
    pub letter_spacing: InputPin<DtyFloat>,
    pub letter_spacing_unit: InputPin<DtyFontUnit>,
    pub alignment: InputPin<DtyTextAlign>,
    /// Maximum line width. Values <= 0 mean unbounded (no wrapping, alignment
    /// has no visible effect).
    pub max_width: InputPin<DtyFloat>,
    pub max_width_unit: InputPin<DtyFontUnit>,
    /// What the `Vh` units are relative to. Fed by `DtnRenderSize` (an op never
    /// reads the render size ambiently).
    pub render_size: InputPin<DtyImageSize>,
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
            self.render_size.from,
        ]
    }
}

pub type OpShapeText = OpShapeTextDesc;

impl Operation for OpShapeTextDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Shape Text")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let font_system = ctx.resolve_font_system(self.font_system.from)?;
        let Value::RichText(rich_text) = ctx.resolve_value(self.text.from)? else {
            return Err(user_error!("Shape-Text expects a RichText input"));
        };
        let rich_text = rich_text.0;
        let line_height_multiplier =
            resolve_float(ctx, &self.line_height_multiplier, "line_height_multiplier")?;
        let letter_spacing = resolve_float(ctx, &self.letter_spacing, "letter_spacing")?;
        let alignment: TextAlign = ctx.resolve_enum(self.alignment.from)?;
        let max_width = resolve_float(ctx, &self.max_width, "max_width")?;
        let render_size = ctx.resolve_image_size(&self.render_size, "render_size")?;
        let canvas_height = render_size.height().max(1) as f32;

        let as_pixels = |value: f32, unit: FontUnit, own_font_size: f32| -> f32 {
            match unit {
                FontUnit::Px => value,
                FontUnit::Vh => (value / 100.0) * canvas_height,
                FontUnit::Em => value * own_font_size,
            }
        };

        // Construct the full string, keeping a byte -> RichChar index mapping so
        // shaped glyphs (addressed by byte offset) can find their source char's
        // animation properties.
        let mut full_text = String::with_capacity(rich_text.len() * 4);
        let mut byte_to_char_index = Vec::new();
        for (i, rich_char) in rich_text.iter().enumerate() {
            let start_len = full_text.len();
            full_text.push(rich_char.character);
            for _ in 0..(full_text.len() - start_len) {
                byte_to_char_index.push(i);
            }
        }

        let mut font_system = font_system
            .lock()
            .map_err(|_| internal_error!("Shape-Text: the font system mutex was poisoned"))?;

        // The buffer metrics are a default; each span overrides them.
        let mut buffer = cosmic_text::Buffer::new(
            &mut font_system,
            cosmic_text::Metrics::new(BASE_FONT_SIZE, BASE_FONT_SIZE * line_height_multiplier),
        );

        let max_width_px = as_pixels(
            max_width,
            resolve_font_unit(ctx, &self.max_width_unit)?,
            BASE_FONT_SIZE,
        );
        buffer.set_size(
            if max_width_px > 0.0 {
                Some(max_width_px)
            } else {
                None
            },
            None,
        );

        // One span per RichChar (cosmic-text merges adjacent identical spans
        // internally, so this costs the same as fewer, bigger spans). See
        // `165-RichText and Per-Character Animation.md`.
        let letter_spacing_unit = resolve_font_unit(ctx, &self.letter_spacing_unit)?;
        let mut spans = Vec::with_capacity(rich_text.len());
        let mut current_byte = 0;
        for rich_char in rich_text.iter() {
            let char_len = rich_char.character.len_utf8();
            let span_str = &full_text[current_byte..current_byte + char_len];
            current_byte += char_len;

            let pixel_size = as_pixels(rich_char.font_size, rich_char.font_unit, BASE_FONT_SIZE);
            // `Em` letter spacing is relative to the character's own font size.
            let letter_spacing_px = as_pixels(letter_spacing, letter_spacing_unit, pixel_size);

            let attrs = cosmic_text::Attrs::new()
                .weight(if rich_char.bold {
                    cosmic_text::Weight::BOLD
                } else {
                    cosmic_text::Weight::NORMAL
                })
                .style(if rich_char.italic {
                    cosmic_text::Style::Italic
                } else {
                    cosmic_text::Style::Normal
                })
                .metrics(cosmic_text::Metrics::new(
                    pixel_size,
                    pixel_size * line_height_multiplier,
                ))
                .letter_spacing(letter_spacing_px);

            spans.push((span_str, attrs));
        }

        buffer.set_rich_text(
            spans,
            &cosmic_text::Attrs::new(),
            cosmic_text::Shaping::Advanced,
            None,
        );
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

                // Map back to the source RichChar for the animation properties.
                let char_index = byte_to_char_index.get(glyph.start).copied().unwrap_or(0);
                let (translation, scale, rotation, color) = match rich_text.get(char_index) {
                    Some(rich_char) => (
                        rich_char.translation,
                        rich_char.scale,
                        rich_char.rotation,
                        rich_char.color,
                    ),
                    None => ([0.0, 0.0], [1.0, 1.0], 0.0, [1.0, 1.0, 1.0, 1.0]),
                };

                // Fold the span color cosmic-text resolved into the RichChar's
                // own (which the animate nodes multiply into), so the glyph
                // carries one final color and nothing downstream meets a
                // cosmic-text type.
                let span_color = match glyph.color_opt {
                    Some(color) => [
                        color.r() as f32 / 255.0,
                        color.g() as f32 / 255.0,
                        color.b() as f32 / 255.0,
                        color.a() as f32 / 255.0,
                    ],
                    None => [1.0, 1.0, 1.0, 1.0],
                };
                glyphs.push(TextGlyph {
                    physical_x: physical.x as f32,
                    physical_y: physical.y as f32,
                    line_y: run.line_y,
                    cache_key: physical.cache_key,
                    translation,
                    scale,
                    rotation,
                    color: std::array::from_fn(|i| span_color[i] * color[i]),
                });
                max_x = max_x.max(physical.x as f32 + glyph.w);
            }
            // `run.line_y` is the top of this line; + line_height gives the
            // total height.
            max_y = max_y.max(run.line_y + run.line_height);
        }

        Ok(vec![Data::TextLayout(Arc::new(TextLayoutData {
            glyphs,
            size: [max_x, max_y],
        }))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
