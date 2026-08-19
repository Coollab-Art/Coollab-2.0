use crate::prelude::*;

#[derive(Debug, Clone)]
pub struct OpEmbeddedFileDesc {
    pub label: Option<String>,
    pub data: Arc<Vec<u8>>,
}

impl OpEmbeddedFileDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

/// The runtime op has no state beyond its desc, so it *is* the desc. See
/// `91-IrNode Unification.md`.
pub type OpEmbeddedFile = OpEmbeddedFileDesc;

impl Operation for OpEmbeddedFileDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("EmbeddedFile")
    }

    fn execute(&mut self, _ctx: &mut GpuContext) -> Result<Vec<Data>> {
        Ok(vec![Data::Bytes(BytesData(self.data.clone()))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        // Everything affecting the output is baked config, immutable for this
        // op instance's lifetime.
        Ok(OpVersion::NeverChanges)
    }
}
