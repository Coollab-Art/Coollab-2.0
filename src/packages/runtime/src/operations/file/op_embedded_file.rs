use crate::prelude::*;

#[derive(Debug, Clone, InputPins)]
pub struct OpEmbeddedFile {
    pub data: Arc<Vec<u8>>,
    /// `utils::stable_hash_of_bytes` of `data`, computed once where the bytes
    /// are embedded: what hashes the op, instead of the bytes themselves - an
    /// embedded texture is several MB.
    pub content_hash: u64,
}

impl std::hash::Hash for OpEmbeddedFile {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        let OpEmbeddedFile {
            data: _,
            content_hash,
        } = self;
        content_hash.hash(hasher);
    }
}

impl Execute for OpEmbeddedFile {
    fn execute(&self, _ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Ok(ExecuteOutcome::Ready(vec![Data::Bytes(BytesData(
            self.data.clone(),
        ))]))
    }
}

impl OpTraits for OpEmbeddedFile {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyBytes::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
