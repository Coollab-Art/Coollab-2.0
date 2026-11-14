use crate::jobs::{Job, JobLane, Placeholder};
use crate::prelude::*;
use cosmic_text::FontSystem;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpParseFont {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl ExecuteJob for OpParseFont {
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let bytes = ctx.resolve(&self.data)?.0;
        Ok(Job {
            name: ctx.op_label()?.to_owned(),
            kind: OperationKind::ParseFont,
            lane: JobLane::Cpu,
            run: Box::new(move || {
                Ok(vec![Data::FontSystem(Arc::new(Mutex::new(font_system(
                    bytes,
                ))))])
            }),
        })
    }
}

impl OpTraits for OpParseFont {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| Some(Placeholder::DefaultFont),
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// The default font, built once: what text is set in with no font file
/// picked (`OpDefaultFont`), and what stands in for a font still loading.
/// Building it parses a font, so the first call is best made outside any
/// frame.
pub(crate) fn default_font_system() -> Arc<Mutex<FontSystem>> {
    static DEFAULT: OnceLock<Arc<Mutex<FontSystem>>> = OnceLock::new();
    DEFAULT
        .get_or_init(|| {
            let bytes: &'static [u8] =
                include_bytes!("../../../ressources/fonts/Roboto-VariableFont_wdth,wght.ttf");
            Arc::new(Mutex::new(font_system(Arc::new(bytes))))
        })
        .clone()
}

/// Shares `bytes` with the font database rather than copying them.
fn font_system(bytes: Arc<dyn AsRef<[u8]> + Send + Sync>) -> FontSystem {
    let mut database = cosmic_text::fontdb::Database::new();
    database.load_font_source(cosmic_text::fontdb::Source::Binary(bytes));
    let locale = sys_locale::get_locale().unwrap_or_else(|| String::from("en-US"));
    FontSystem::new_with_locale_and_db(locale, database)
}
