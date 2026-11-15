use crate::prelude::*;

#[derive(Debug, Clone, InputPins)]
pub struct OpEmbeddedFile {
    pub label: Option<String>,
    pub data: Arc<Vec<u8>>,
    /// `utils::stable_hash_of_bytes` of `data`, computed once where the bytes
    /// are embedded: what hashes the op, instead of the bytes themselves - an
    /// embedded texture is several MB.
    pub content_hash: u64,
}

impl std::hash::Hash for OpEmbeddedFile {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        let OpEmbeddedFile {
            label,
            data: _,
            content_hash,
        } = self;
        label.hash(hasher);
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
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
