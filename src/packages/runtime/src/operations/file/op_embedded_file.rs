use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpEmbeddedFile {
    pub label: Option<String>,
    pub data: Arc<Vec<u8>>,
}

impl Execute for OpEmbeddedFile {
    fn execute(&self, _ctx: &mut GpuContext) -> Result<OpOutput> {
        Ok(OpOutput::Ready(vec![Data::Bytes(BytesData(
            self.data.clone(),
        ))]))
    }
}
