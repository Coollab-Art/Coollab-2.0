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
    pub text: InputPin<String>,
    pub size: InputPin<f32>,
    pub line_height_multiplier: InputPin<f32>,
    pub letter_spacing: InputPin<f32>,
    pub alignment: InputPin<dtype::Enum>,
    /// Maximum line width in pixels. Values <= 0 mean unbounded (no wrapping,
    /// alignment has no visible effect).
    pub max_width: InputPin<f32>,
}

impl OpShapeTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![
            self.font_system.from,
            self.text.from,
            self.size.from,
            self.line_height_multiplier.from,
            self.letter_spacing.from,
            self.alignment.from,
            self.max_width.from,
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
        let size_value = ctx.resolve_value(self.desc.size.from)?;
        let lh_mult_value = ctx.resolve_value(self.desc.line_height_multiplier.from)?;
        let ls_value = ctx.resolve_value(self.desc.letter_spacing.from)?;
        let alignment: TextAlign = resolve_enum(ctx, self.desc.alignment.clone())?;
        let max_width_value = ctx.resolve_value(self.desc.max_width.from)?;

        let font_system_arc = match font_system_data {
            Data::FontSystem(fs) => fs,
            _ => return Err("OpShapeText: Expected FontSystem input".into()),
        };
        let text = match text_value {
            Value::String(s) => s.0,
            _ => return Err("OpShapeText: Expected String input".into()),
        };
        let size = match size_value {
            Value::Float(f) => f.0,
            _ => return Err("OpShapeText: Expected Float input".into()),
        };
        let line_height_multiplier = match lh_mult_value {
            Value::Float(f) => f.0,
            _ => return Err("OpShapeText: Expected Float input for line_height_multiplier".into()),
        };
        let letter_spacing = match ls_value {
            Value::Float(f) => f.0,
            _ => return Err("OpShapeText: Expected Float input for letter_spacing".into()),
        };
        let max_width = match max_width_value {
            Value::Float(f) => f.0,
            _ => return Err("OpShapeText: Expected Float input for max_width".into()),
        };

        let mut font_system = font_system_arc.lock().unwrap(); // unwrap() is safe: no other code panics while holding this lock
        let line_height = size * line_height_multiplier;
        let mut buffer = cosmic_text::Buffer::new(&mut font_system, cosmic_text::Metrics::new(size, line_height));
        
        let width = if max_width > 0.0 { Some(max_width) } else { None };
        buffer.set_size(width, None);
        buffer.set_text(&text, &cosmic_text::Attrs::new().letter_spacing(letter_spacing), cosmic_text::Shaping::Advanced, None);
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
                glyphs.push(crate::prelude::TextGlyph {
                    physical_x: physical.x as f32,
                    physical_y: physical.y as f32,
                    line_y: run.line_y,
                    cache_key: physical.cache_key,
                    color_opt: glyph.color_opt,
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
