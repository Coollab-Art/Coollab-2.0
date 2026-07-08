use crate::prelude::*;
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpShapeTextDesc {
    pub label: Option<String>,
    pub font_system: InputPin<crate::prelude::Data>,
    pub text: InputPin<String>,
    pub size: InputPin<f32>,
}

impl OpShapeTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.font_system.from, self.text.from, self.size.from]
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

impl Operation for OpShapeText {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("ShapeText")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let font_system_data = ctx.resolve_data(self.desc.font_system.from)?;
        let text_value = ctx.resolve_value(self.desc.text.from)?;
        let size_value = ctx.resolve_value(self.desc.size.from)?;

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

        let mut font_system = font_system_arc.lock().unwrap();
        let mut buffer = cosmic_text::Buffer::new(&mut font_system, cosmic_text::Metrics::new(size, size));
        
        buffer.set_size(None, None);
        buffer.set_text(&text, &cosmic_text::Attrs::new(), cosmic_text::Shaping::Advanced, None);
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
