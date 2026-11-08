use crate::jobs::{Job, JobLane};
use crate::prelude::*;
use cosmic_text::FontSystem;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Hash)]
pub struct OpParseFont {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl OpParseFont {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.data.from]
    }
}

impl Execute for OpParseFont {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Parse Font")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Execution> {
        let bytes = ctx.resolve(&self.data)?.0;
        Ok(Execution::Job(Job {
            name: self.label().to_owned(),
            lane: JobLane::Cpu,
            run: Box::new(move || {
                Ok(vec![Data::FontSystem(Arc::new(Mutex::new(font_system(
                    &bytes,
                ))))])
            }),
        }))
    }
}

/// The fonts in `bytes`, or the default font when there are none.
pub(crate) fn font_system(bytes: &[u8]) -> FontSystem {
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
