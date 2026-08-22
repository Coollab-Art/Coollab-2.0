use crate::prelude::*;
use cosmic_text::FontSystem;
use std::sync::{Arc, Mutex};
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpLoadFontDesc {
    pub label: Option<String>,
    /// An empty path means "use the system fonts".
    pub path: InputPin<DtyPath>,
}

impl OpLoadFontDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.path.from]
    }
}

#[derive(Debug)]
pub struct OpLoadFont {
    desc: OpLoadFontDesc,
    font_system: Option<Arc<Mutex<FontSystem>>>,
}

impl OpLoadFont {
    pub fn new(desc: &OpLoadFontDesc) -> Self {
        Self {
            desc: desc.clone(),
            font_system: None,
        }
    }
}

impl Operation for OpLoadFont {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("Load Font")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let Value::Path(path) = ctx.resolve_value(self.desc.path.from)? else {
            return Err("Load-Font expects a Path input".into());
        };

        if self.font_system.is_none() {
            if path.raw().as_os_str().is_empty() {
                self.font_system = Some(Arc::new(Mutex::new(FontSystem::new())));
            } else {
                let canonical = path.canonical()?;
                let mut db = cosmic_text::fontdb::Database::new();
                db.load_font_file(canonical.as_ref()).map_err(|e| {
                    format!("Failed to load font from {}: {e}", canonical.display())
                })?;
                let locale = sys_locale::get_locale().unwrap_or_else(|| String::from("en-US"));
                self.font_system = Some(Arc::new(Mutex::new(FontSystem::new_with_locale_and_db(
                    locale, db,
                ))));
            }
        }
        let font_system = self
            .font_system
            .clone()
            .ok_or("Load-Font: font system was not created")?;
        Ok(vec![Data::FontSystem(font_system)])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    // Like `LoadFile`, this reads the filesystem but versions as a pure function
    // of its path pin - a font file edited under a stable path does not
    // invalidate (the loaded font is cached for the op's lifetime anyway).
    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
