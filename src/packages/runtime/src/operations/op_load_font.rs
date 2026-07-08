use crate::prelude::*;
use std::sync::{Arc, Mutex};
use cosmic_text::FontSystem;

#[derive(Debug, Clone)]
pub struct OpLoadFontDesc {
    pub label: Option<String>,
}

impl OpLoadFontDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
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
        self.desc.label.as_deref().unwrap_or("LoadFont")
    }

    fn execute(&mut self, _ctx: &mut GpuContext) -> Result<Data> {
        if self.font_system.is_none() {
            self.font_system = Some(Arc::new(Mutex::new(FontSystem::new())));
        }
        Ok(Data::FontSystem(self.font_system.as_ref().unwrap().clone()))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        Ok(OpVersion::NeverChanges)
    }
}
