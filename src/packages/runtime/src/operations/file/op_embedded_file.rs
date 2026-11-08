use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpEmbeddedFile {
    pub label: Option<String>,
    pub data: Arc<Vec<u8>>,
}

impl OpEmbeddedFile {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

impl Execute for OpEmbeddedFile {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("EmbeddedFile")
    }

    fn execute(&self, _ctx: &mut GpuContext) -> Result<OpOutput> {
        Ok(OpOutput::Ready(vec![Data::Bytes(BytesData(
            self.data.clone(),
        ))]))
    }
}
