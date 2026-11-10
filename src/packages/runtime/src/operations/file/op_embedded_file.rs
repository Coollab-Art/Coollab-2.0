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
