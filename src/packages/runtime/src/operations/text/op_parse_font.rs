use crate::jobs::{Job, JobLane};
use crate::prelude::*;
use cosmic_text::FontSystem;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpParseFont {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl Execute for OpParseFont {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let bytes = ctx.resolve(&self.data)?.0;
        Ok(OpOutput::Job(Job {
            name: ctx.op_label()?.to_owned(),
            lane: JobLane::Cpu,
            run: Box::new(move || {
                Ok(vec![Data::FontSystem(Arc::new(Mutex::new(font_system(
                    &bytes,
                ))))])
            }),
        }))
    }
}

/// The default font, built once: what stands in for a font still loading.
/// Building it parses a font, so the first call is best made outside any
/// frame.
pub(crate) fn default_font_system() -> Arc<Mutex<FontSystem>> {
    static DEFAULT: OnceLock<Arc<Mutex<FontSystem>>> = OnceLock::new();
    DEFAULT
        .get_or_init(|| Arc::new(Mutex::new(font_system(&[]))))
        .clone()
}

/// The fonts in `bytes`, or the default font when there are none.
fn font_system(bytes: &[u8]) -> FontSystem {
    let mut db = cosmic_text::fontdb::Database::new();
    if bytes.is_empty() {
        db.load_font_data(
            include_bytes!("../../../ressources/fonts/Roboto-VariableFont_wdth,wght.ttf").to_vec(),
        );
    } else {
        db.load_font_data(bytes.to_vec());
    }
    let locale = sys_locale::get_locale().unwrap_or_else(|| String::from("en-US"));
    FontSystem::new_with_locale_and_db(locale, db)
}
