use crate::prelude::*;
use cosmic_text::FontSystem;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct OpParseFontDesc {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl OpParseFontDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.data.from]
    }
}

#[derive(Debug)]
pub struct OpParseFont {
    desc: OpParseFontDesc,
    font_system: Option<Arc<Mutex<FontSystem>>>,
}

impl OpParseFont {
    pub fn new(desc: &OpParseFontDesc) -> Self {
        Self {
            desc: desc.clone(),
            font_system: None,
        }
    }
}

impl Operation for OpParseFont {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("Parse Font")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let bytes = ctx.resolve_bytes(self.desc.data.from)?;

        if self.font_system.is_none() {
            let mut db = cosmic_text::fontdb::Database::new();
            if bytes.is_empty() {
                db.load_font_data(
                    include_bytes!("../../../ressources/fonts/Roboto-VariableFont_wdth,wght.ttf")
                        .to_vec(),
                );
            } else {
                db.load_font_data(bytes.to_vec());
            }
            let locale = sys_locale::get_locale().unwrap_or_else(|| String::from("en-US"));
            self.font_system = Some(Arc::new(Mutex::new(FontSystem::new_with_locale_and_db(
                locale, db,
            ))));
        }
        let font_system = self
            .font_system
            .clone()
            .ok_or("Parse-Font: font system was not created")?;
        Ok(vec![Data::FontSystem(font_system)])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
